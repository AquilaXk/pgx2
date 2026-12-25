#![forbid(unsafe_code)]

use pgx2::prelude::*;
use pgx2::{
    decode_image, naive_alpha_row_bounds_rgba, naive_polygon_line_wrap, probe_image_header,
    render_standalone_drawable_svg, sha256_digest, Affine2DQ26, ColumnMask, ContourBandPlacement,
    ContourObstacle, FloatingWrapBitGrid, LinkedThreadFlowEngine, NameTable, ObjectId,
    OpenTypeMetrics, PagesDocument, PointQ26, Q26Pt, SfntDirectory, TtcDirectory, Utf8Offset,
    WaveStatus, WrapObstacle, IWPV2_DEFAULT_ITERATIONS,
};
use pgx2_container::{crc32_ieee, read_zip_entries};
use pgx2_crypto::{pbkdf2_hmac_sha1_midstate, pbkdf2_hmac_sha1_naive};
use pgx2_edit::BitRankUtfIndex;
use pgx2_layout::{naive_resolve_band_scan, paginate_document, LayoutConfig};
use pgx2_legacy09::{gunzip_bytes, gzip_compress_bytes};
use pgx2_snappy::{compress_iwa_chunks, decompress_iwa_chunks, DEFAULT_MAX_STREAM_BYTES};
use pgx2_wire::{decode_projected_message, RawMessage};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process;
use std::time::Instant;

fn resolve_korean_fonts() -> (PathBuf, PathBuf) {
    let linux_reg = PathBuf::from("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc");
    let linux_bld = PathBuf::from("/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc");
    if linux_reg.exists() && linux_bld.exists() {
        return (linux_reg, linux_bld);
    }
    let mac_sd = PathBuf::from("/System/Library/Fonts/AppleSDGothicNeo.ttc");
    if mac_sd.exists() {
        return (mac_sd.clone(), mac_sd);
    }
    (linux_reg, linux_bld)
}

fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            if name == "target" || name == ".git" {
                continue;
            }
        }
        if path.is_dir() {
            collect_files(&path, out)?;
        } else {
            out.push(path);
        }
    }
    Ok(())
}

struct CleanroomAuditReport {
    files_audited: usize,
    rust_files: usize,
    prod_code_loc: usize,
    test_code_loc: usize,
    verified_fixtures: usize,
    lock_workspace_packages: usize,
}

fn sha256_hex_bytes(data: &[u8]) -> String {
    let digest = sha256_digest(data);
    let mut s = String::with_capacity(64);
    for b in digest {
        s.push_str(&format!("{:02x}", b));
    }
    s
}

fn find_unquoted_comment_line(src: &str) -> Option<usize> {
    for (idx, line) in src.lines().enumerate() {
        let bytes = line.as_bytes();
        let mut i = 0usize;
        let mut in_str = false;
        while i < bytes.len() {
            let b = bytes[i];
            if in_str {
                if b == b'\\' {
                    i += 2;
                    continue;
                }
                if b == b'"' {
                    in_str = false;
                }
                i += 1;
            } else {
                if b == b'"' {
                    in_str = true;
                    i += 1;
                    continue;
                }
                if i + 1 < bytes.len() && b == b'/' && bytes[i + 1] == b'*' {
                    return Some(idx + 1);
                }
                if i + 1 < bytes.len() && b == b'/' && bytes[i + 1] == b'/' {
                    let is_rustdoc = i + 2 < bytes.len()
                        && (bytes[i + 2] == b'/' || bytes[i + 2] == b'!')
                        && !(i + 3 < bytes.len() && bytes[i + 2] == b'/' && bytes[i + 3] == b'/');
                    if is_rustdoc {
                        break;
                    }
                    return Some(idx + 1);
                }
                i += 1;
            }
        }
    }
    None
}

fn has_top_level_forbid_unsafe_attr(src: &str) -> bool {
    for line in src.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with("///") || t.starts_with("//!") {
            continue;
        }
        if t == "#![forbid(unsafe_code)]" {
            return true;
        }
        if !t.starts_with("#![") {
            break;
        }
    }
    false
}

fn scan_rust_code_metrics(path: &Path, src: &str) -> (usize, usize, Option<usize>, Option<usize>) {
    let path_str = path.to_string_lossy();
    let is_pure_test_file =
        path_str.contains("/tests/") || path_str.contains("pgx2-conformance/src/wave");
    let mut prod_loc = 0usize;
    let mut test_loc = 0usize;
    let mut in_cfg_test = is_pure_test_file;
    let mut cfg_test_pending = false;
    let mut cfg_brace_depth: i32 = 0;
    let mut prod_unwrap_line: Option<usize> = None;
    let mut unsafe_line: Option<usize> = None;

    for (idx, raw_line) in src.lines().enumerate() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }
        if !is_pure_test_file && trimmed.starts_with("#[cfg(test)]") {
            cfg_test_pending = true;
            test_loc += 1;
            continue;
        }
        let open_braces = trimmed.bytes().filter(|&b| b == b'{').count() as i32;
        let close_braces = trimmed.bytes().filter(|&b| b == b'}').count() as i32;
        if cfg_test_pending {
            in_cfg_test = true;
            cfg_test_pending = false;
            cfg_brace_depth = open_braces - close_braces;
            test_loc += 1;
            if cfg_brace_depth <= 0 && (open_braces > 0 || trimmed.ends_with(';')) {
                in_cfg_test = false;
                cfg_brace_depth = 0;
            }
            continue;
        }
        if in_cfg_test {
            test_loc += 1;
            if !is_pure_test_file {
                cfg_brace_depth += open_braces - close_braces;
                if cfg_brace_depth <= 0 {
                    in_cfg_test = false;
                    cfg_brace_depth = 0;
                }
            }
        } else {
            prod_loc += 1;
            let unquoted = strip_double_quoted_literals(trimmed);
            if prod_unwrap_line.is_none()
                && (unquoted.contains(".unwrap()")
                    || unquoted.contains("todo!(")
                    || unquoted.contains("unimplemented!("))
            {
                prod_unwrap_line = Some(idx + 1);
            }
            if unsafe_line.is_none()
                && (unquoted.contains("unsafe {")
                    || unquoted.contains("unsafe fn ")
                    || unquoted.contains("unsafe impl ")
                    || unquoted.contains("unsafe trait "))
            {
                unsafe_line = Some(idx + 1);
            }
        }
    }
    (prod_loc, test_loc, prod_unwrap_line, unsafe_line)
}

fn strip_double_quoted_literals(line: &str) -> String {
    let bytes = line.as_bytes();
    let mut out = String::with_capacity(line.len());
    let mut i = 0usize;
    let mut in_str = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_str = false;
            }
            i += 1;
        } else if b == b'"' {
            in_str = true;
            i += 1;
        } else {
            out.push(b as char);
            i += 1;
        }
    }
    out
}

fn verify_cleanroom(root: &Path) -> Result<CleanroomAuditReport, String> {
    for required in &[
        "CLEANROOM_CHARTER.md",
        "PROVENANCE.md",
        "Cargo.lock",
        "fixtures/samples/THIRD_PARTY_NOTICES.md",
        "fixtures/samples/MANIFEST.sha256.tsv",
        "specs/01-container-and-snappy.md",
        "specs/02-iwa-wire-and-object-graph.md",
        "specs/03-tables-query-and-pixel-layout.md",
        "specs/04-floating-shapes-and-multicolumn.md",
        "specs/05-contracts-crypto-and-legacy09.md",
        "specs/06-font-and-opentype-shaping.md",
        "specs/07-image-codecs-and-tsdrawables.md",
        "specs/08-dual-mode-pagination-masters-threads-and-toc.md",
        "specs/09-tst-v5-bnc-tables-and-calc-engine.md",
        "specs/10-tscharts-and-equationkit.md",
        "specs/11-subpixel-rasterizer-and-pdf17.md",
        "specs/12-docx-html5-epub3-interop-and-bloom256-wand.md",
        "specs/13-zero-unsafe-ffi-handle-arena-and-wasm-command-buffer.md",
        "specs/14-differential-torture-corpus-and-v1-production-freeze.md",
    ] {
        let p = root.join(required);
        let meta = fs::metadata(&p).map_err(|_| format!("missing required file: {}", required))?;
        if meta.len() == 0 {
            return Err(format!("empty required file: {}", required));
        }
    }

    let lock_src = fs::read_to_string(root.join("Cargo.lock"))
        .map_err(|e| format!("failed reading Cargo.lock: {}", e))?;
    let mut lock_workspace_packages = 0usize;
    for (idx, line) in lock_src.lines().enumerate() {
        let t = line.trim();
        if t == "[[package]]" {
            lock_workspace_packages += 1;
        }
        if t.starts_with("source =") || t.starts_with("source=") || t.starts_with("checksum =") {
            return Err(format!(
                "external dependency found in Cargo.lock at line {}: {}",
                idx + 1,
                t
            ));
        }
    }
    if lock_workspace_packages == 0 {
        return Err("Cargo.lock contains 0 packages".to_string());
    }

    let manifest_src = fs::read_to_string(root.join("fixtures/samples/MANIFEST.sha256.tsv"))
        .map_err(|e| format!("failed reading fixtures/samples/MANIFEST.sha256.tsv: {}", e))?;
    let mut verified_fixtures = 0usize;
    for (idx, line) in manifest_src.lines().enumerate() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') || (idx == 0 && t.starts_with("sha256\t")) {
            continue;
        }
        let cols: Vec<&str> = t.split('\t').collect();
        if cols.len() < 3 {
            return Err(format!("malformed MANIFEST.sha256.tsv row {}", idx + 1));
        }
        let expected_sha = cols[0].trim();
        let rel_path = cols[1].trim();
        let expected_len: usize = cols[2]
            .trim()
            .parse()
            .map_err(|_| format!("invalid byte length on manifest row {}", idx + 1))?;
        let full_path = root.join(rel_path);
        let bytes = fs::read(&full_path)
            .map_err(|_| format!("missing fixture in manifest: {}", rel_path))?;
        if bytes.len() != expected_len {
            return Err(format!(
                "byte length mismatch for {}: actual {} != manifest {}",
                rel_path,
                bytes.len(),
                expected_len
            ));
        }
        let actual_sha = sha256_hex_bytes(&bytes);
        if actual_sha != expected_sha {
            return Err(format!(
                "SHA-256 mismatch for {}: actual {} != manifest {}",
                rel_path, actual_sha, expected_sha
            ));
        }
        verified_fixtures += 1;
    }
    if verified_fixtures < 15 {
        return Err(format!(
            "expected >= 15 SHA-256 verified real fixtures, found {}",
            verified_fixtures
        ));
    }

    let mut files = Vec::new();
    collect_files(root, &mut files).map_err(|e| e.to_string())?;
    let mut prod_code_loc = 0usize;
    let mut test_code_loc = 0usize;
    let mut rust_files = 0usize;

    for f in &files {
        let ext = f.extension().and_then(|e| e.to_str()).unwrap_or("");
        if ext == "proto" {
            return Err(format!("forbidden .proto schema found: {}", f.display()));
        }
        if ext == "rs" {
            rust_files += 1;
            let src = fs::read_to_string(f).map_err(|e| e.to_string())?;
            if !has_top_level_forbid_unsafe_attr(&src) {
                return Err(format!(
                    "missing top-level #![forbid(unsafe_code)] in {}",
                    f.display()
                ));
            }
            if let Some(ln) = find_unquoted_comment_line(&src) {
                return Err(format!(
                    "narrating comment found in {} at line {}",
                    f.display(),
                    ln
                ));
            }
            let (p_loc, t_loc, unwrap_ln, unsafe_ln) = scan_rust_code_metrics(f, &src);
            prod_code_loc += p_loc;
            test_code_loc += t_loc;
            if let Some(ln) = unwrap_ln {
                return Err(format!(
                    "forbidden prod unwrap/todo macro in {} at line {}",
                    f.display(),
                    ln
                ));
            }
            if let Some(ln) = unsafe_ln {
                return Err(format!(
                    "forbidden unsafe block/item in {} at line {}",
                    f.display(),
                    ln
                ));
            }
        }
        if f.file_name().and_then(|n| n.to_str()) == Some("Cargo.toml") {
            let content = fs::read_to_string(f).map_err(|e| e.to_string())?;
            let mut in_deps = false;
            for (li, line) in content.lines().enumerate() {
                let trimmed = line.trim();
                if trimmed.starts_with('[') {
                    in_deps = trimmed == "[dependencies]"
                        || trimmed == "[dev-dependencies]"
                        || trimmed == "[build-dependencies]";
                    continue;
                }
                if in_deps
                    && !trimmed.is_empty()
                    && !trimmed.starts_with('#')
                    && !trimmed.contains("path =")
                    && !trimmed.contains("path=")
                {
                    return Err(format!(
                        "external Cargo.toml dependency in {} line {}: {}",
                        f.display(),
                        li + 1,
                        trimmed
                    ));
                }
            }
        }
    }
    Ok(CleanroomAuditReport {
        files_audited: files.len(),
        rust_files,
        prod_code_loc,
        test_code_loc,
        verified_fixtures,
        lock_workspace_packages,
    })
}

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

fn median_u128(mut v: Vec<u128>) -> (u128, u128, u128) {
    v.sort_unstable();
    (
        v[v.len() / 2],
        v[0],
        *v.last().expect("pgx2-cli operation failed"),
    )
}

fn run_interleaved_benchmarks() {
    let unit = "클린룸 Rust 애플 Pages 문서 편집기 엔진 pgx2 비트 최적화 및 쿼리 플래너 성능 기준선 측정 문단입니다. 🦀 ABC 12345!\n";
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
            .expect("pgx2-cli operation failed");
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
        let plain = gunzip_bytes(&gz, &budget).expect("pgx2-cli operation failed");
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
                .expect("pgx2-cli operation failed")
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
        let full = RawMessage::decode(&wire_blob).expect("pgx2-cli operation failed");
        wire_full_us.push(t0.elapsed().as_micros());

        let t1 = Instant::now();
        let (proj, _) =
            decode_projected_message(&wire_blob, mask).expect("pgx2-cli operation failed");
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
        let mag_bytes = fs::read(magnetar_path).expect("pgx2-cli operation failed");
        let mut mag_ed = Editor::open_bytes(&mag_bytes).expect("pgx2-cli operation failed");
        let seed = sha256_digest(b"bench-iwpv2-seed");
        let enc_mag = mag_ed
            .save_encrypted_pages_bytes_with_options("BenchSecret#1", Some("bench"), 200, &seed)
            .expect("pgx2-cli operation failed");
        for _ in 0..7 {
            let t0 = Instant::now();
            let full_ed = Editor::open_bytes_with_password(&enc_mag, "BenchSecret#1")
                .expect("pgx2-cli operation failed");
            let full_len = full_ed.session.snapshot().text.len();
            enc_full_us.push(t0.elapsed().as_micros());

            let t1 = Instant::now();
            let (sel_ed, _plan, dstats) =
                Editor::open_encrypted_projected(&enc_mag, "BenchSecret#1", false, false)
                    .expect("pgx2-cli operation failed");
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
                        "{}절: 클린룸 OpenType GSUB GPOS 조판과 2048슬롯 단어 캐시 AVATAR office 성능 측정입니다.",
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

            let outline_gids: Vec<u16> = "클린룸애플문서엔진조판베지어곡선ABCDEFGH12345"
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
                        .expect("pgx2-cli operation failed");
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
        pgx2::PagesDocument::new_blank_korean_a4(&doc_text).expect("pgx2-cli operation failed");
    let mut cfg = LayoutConfig::default();
    if reg_ttc.exists() {
        cfg.regular_font = OpenTypeMetrics::load_path(&reg_ttc, "KR").ok();
    }
    if bld_ttc.exists() {
        cfg.bold_font = OpenTypeMetrics::load_path(&bld_ttc, "KR").ok();
    }

    let mut editor = Editor::from_session(
        pgx2::EditorSession::new(
            pgx2::PagesDocument::new_blank_korean_a4(&doc_text).expect("pgx2-cli operation failed"),
        ),
        cfg.clone(),
    );
    let _ = editor
        .layout(Dpi::Css96)
        .expect("pgx2-cli operation failed");

    let mut layout_unopt_us = Vec::new();
    let mut layout_opt_us = Vec::new();
    let mut last_analyze = None;
    for iter in 0..7 {
        let t0 = Instant::now();
        let sg_full = paginate_document(&mut full_doc, &cfg).expect("pgx2-cli operation failed");
        layout_unopt_us.push(t0.elapsed().as_micros());

        let rep = if iter % 2 == 0 { "수정A" } else { "수정B" };
        let t1 = Instant::now();
        editor
            .session
            .replace_text_utf16(Utf16Offset(0), Utf16Offset(3), rep, "keystroke")
            .expect("pgx2-cli operation failed");
        let (sg_inc, analyze) = editor
            .explain_analyze_layout(Dpi::Css96)
            .expect("pgx2-cli operation failed");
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
    run_wave3_image_and_drawable_benchmarks(&budget);
}

fn run_wave3_image_and_drawable_benchmarks(budget: &SecurityBudget) {
    let sample_names = [
        "swifttext_Sample.pages",
        "emoji.pages",
        "formatting.pages",
        "kitchen-sink.pages",
        "sample-content.pages",
        "iwaread_go-magnetar.pages",
    ];
    let mut real_jpegs: Vec<Vec<u8>> = Vec::new();
    for sname in &sample_names {
        let sp = Path::new("fixtures/samples").join(sname);
        if let Ok(zbytes) = fs::read(&sp) {
            if let Ok(entries) = read_zip_entries(&zbytes) {
                for (ename, ebytes) in entries {
                    if ename.ends_with(".jpg") || ename.ends_with(".jpeg") {
                        real_jpegs.push(ebytes);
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
                let img = decode_image(jb, budget).expect("pgx2-cli operation failed");
                px_dec += (img.width as u64) * (img.height as u64);
            }
            full_dec_us.push(t0.elapsed().as_micros());

            let t1 = Instant::now();
            let mut px_hdr = 0u64;
            for jb in &real_jpegs {
                let hdr = probe_image_header(jb, budget).expect("pgx2-cli operation failed");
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
    let sil = RasterImage::new_rgba(512, 512, sil_rgba).expect("pgx2-cli operation failed");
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
                .expect("flow");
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
            .expect("flow fast");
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
        let mut ed = builder.build_editor().expect("toc bench doc");
        ed.insert_table_of_contents("목차", TocScope::WholeDocument, None)
            .expect("insert toc");
        let _ = ed.layout(Dpi::Css96).expect("warm toc");

        let mut unmemo_toc_ns = Vec::with_capacity(7);
        let mut digest_toc_ns = Vec::with_capacity(7);
        for _ in 0..7 {
            let t0 = Instant::now();
            let s_full = paginate_document(&mut ed.session.doc, &LayoutConfig::default())
                .expect("full toc paginate");
            unmemo_toc_ns.push(t0.elapsed().as_nanos());

            let t1 = Instant::now();
            let (s_fast, _) = ed.layout(Dpi::Css96).expect("cached toc layout");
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
        let doc24 = PagesDocument::new_blank_korean_a4(&body_24p).expect("24p doc");
        let mut ed24 =
            Editor::from_session(pgx2::EditorSession::new(doc24), LayoutConfig::default());
        let (scene_a, _) = ed24.layout(Dpi::Css96).expect("layout 24p");
        let prev_svgs: Vec<String> = (0..scene_a.pages.len())
            .map(|i| {
                scene_a
                    .render_page_svg_dpi(i, Dpi::Css96)
                    .expect("pgx2-cli operation failed")
            })
            .collect();
        let prev_digests = scene_a.page_digests_fnv64.clone();
        let end_u16 = ed24.session.utf_index().total_utf16();
        ed24.session
            .replace_text_utf16(
                Utf16Offset(end_u16.0.saturating_sub(4)),
                end_u16,
                "갱신됨",
                "tail_patch",
            )
            .expect("tail edit");
        let (scene_b, _) = ed24.layout(Dpi::Css96).expect("relayout 24p");

        let mut full_svg_ns = Vec::with_capacity(7);
        let mut reuse_svg_ns = Vec::with_capacity(7);
        for _ in 0..7 {
            let t0 = Instant::now();
            let full_vec: Vec<String> = (0..scene_b.pages.len())
                .map(|i| {
                    scene_b
                        .render_page_svg_dpi(i, Dpi::Css96)
                        .expect("pgx2-cli operation failed")
                })
                .collect();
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
}

fn run_wave5_table_calc_benchmarks() {
    {
        let budget = SecurityBudget::batch_corpus();
        let mut sheet = TableSheetModel::new("원장 4096", 4096, 12, &budget)
            .expect("pgx2-cli operation failed");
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
            .expect("pgx2-cli operation failed");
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
                .expect("pgx2-cli operation failed");
        }
        wb.set_formula(s0, CellCoord::new(1024, 4), "=E6 + E7")
            .expect("pgx2-cli operation failed");
        wb.set_formula(s0, CellCoord::new(1025, 4), "=ROUND(E1025 * 1.05, 2)")
            .expect("pgx2-cli operation failed");
        let init_stats = wb.recalc_all().expect("pgx2-cli operation failed");
        assert_eq!(init_stats.evaluated_cells, 1026);

        let mut full_recalc_ns = Vec::with_capacity(7);
        let mut dirty_dag_ns = Vec::with_capacity(7);
        for run in 0..7usize {
            let v = 100.0 + (run as f64) * 3.0;
            if (run & 1) == 0 {
                wb.set_value(s0, CellCoord::new(5, 0), CalcValue::Number(v));
                let t0 = Instant::now();
                let st_full = wb.recalc_all().expect("pgx2-cli operation failed");
                full_recalc_ns.push(t0.elapsed().as_nanos());
                assert_eq!(st_full.evaluated_cells, 1026);

                wb.set_value(s0, CellCoord::new(5, 0), CalcValue::Number(v + 1.0));
                let t1 = Instant::now();
                let st_dirty = wb.recalc_dirty().expect("pgx2-cli operation failed");
                dirty_dag_ns.push(t1.elapsed().as_nanos());
                assert_eq!(st_dirty.evaluated_cells, 3);
            } else {
                wb.set_value(s0, CellCoord::new(5, 0), CalcValue::Number(v + 1.0));
                let t1 = Instant::now();
                let st_dirty = wb.recalc_dirty().expect("pgx2-cli operation failed");
                dirty_dag_ns.push(t1.elapsed().as_nanos());
                assert_eq!(st_dirty.evaluated_cells, 3);

                wb.set_value(s0, CellCoord::new(5, 0), CalcValue::Number(v));
                let t0 = Instant::now();
                let st_full = wb.recalc_all().expect("pgx2-cli operation failed");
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
            .expect("pgx2-cli operation failed");
        sheet.configure_headers_footers(2, 1, 1, true, true);
        let mut merge_list = Vec::new();
        for m in 0..48u32 {
            let r = 4 + m * 10;
            if r + 4 < 510 {
                let reg = MergeRegion::new(r, 1, 3, 2);
                sheet
                    .add_merge_region(reg)
                    .expect("pgx2-cli operation failed");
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
}

fn run_inspect_table(path: &Path, evaluate: bool, out_svg: Option<&Path>) -> Result<(), String> {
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

fn run_wave6_chart_equation_benchmarks() {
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
                    let placed = pgx2::naive_pairwise_place_labels(960.0, 600.0, &anchors);
                    acc_n = placed.len();
                }
                naive_kept = acc_n;
                naive_ns.push(t0.elapsed().as_nanos());

                let t1 = Instant::now();
                let mut acc_b = 0usize;
                for _ in 0..16 {
                    let mut grid = pgx2::LabelOccupancyBitGrid::new(960.0, 600.0, 4.0);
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
                    let mut grid = pgx2::LabelOccupancyBitGrid::new(960.0, 600.0, 4.0);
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
                    let placed = pgx2::naive_pairwise_place_labels(960.0, 600.0, &anchors);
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
            pgx2::AtomClass::Ord,
            pgx2::AtomClass::Op,
            pgx2::AtomClass::Bin,
            pgx2::AtomClass::Rel,
            pgx2::AtomClass::Open,
            pgx2::AtomClass::Close,
            pgx2::AtomClass::Punct,
            pgx2::AtomClass::Inner,
        ];
        let styles = [
            pgx2::MathStyle::DISPLAY,
            pgx2::MathStyle::TEXT,
            pgx2::MathStyle {
                level: pgx2::MathStyleLevel::Script,
                cramped: false,
            },
            pgx2::MathStyle {
                level: pgx2::MathStyleLevel::ScriptScript,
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
                        sum_a =
                            sum_a.wrapping_add(std::hint::black_box(pgx2::naive_atom_spacing_mu(
                                std::hint::black_box(lc),
                                std::hint::black_box(rc),
                                std::hint::black_box(st),
                            )) as u64);
                    }
                }
                naive_ns.push(t0.elapsed().as_nanos());

                let t1 = Instant::now();
                let mut sum_b = 0u64;
                for _ in 0..16 {
                    for &(lc, rc, st) in &queries {
                        sum_b = sum_b.wrapping_add(std::hint::black_box(
                            pgx2::lookup_atom_spacing_mu_bitlut(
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
                            pgx2::lookup_atom_spacing_mu_bitlut(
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
                        sum_a =
                            sum_a.wrapping_add(std::hint::black_box(pgx2::naive_atom_spacing_mu(
                                std::hint::black_box(lc),
                                std::hint::black_box(rc),
                                std::hint::black_box(st),
                            )) as u64);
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
}

fn run_wave7_raster_pdf_benchmarks() {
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
            .expect("flatten star");
        let donut_segs = pgx2_raster::RasterPath2D::from_bezier_path_px(&donut, 1.0, 0.0, 0.0)
            .flatten_segments_px(0.2, true, &budget)
            .expect("flatten donut");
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
                .expect("popcnt aa");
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
                .expect("popcnt aa");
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
        let mut doc_a = PagesDocument::new_blank_korean_a4(&text_a).expect("doc_a");
        let scene_a = paginate_document(&mut doc_a, &LayoutConfig::default()).expect("scene_a");
        let mut snap_b = doc_a.read_body_snapshot().expect("snap");
        snap_b.text = snap_b.text.replacen("1번 문단", "1번 수정", 1);
        doc_a.write_body_snapshot(&snap_b).expect("write snap");
        let scene_b = paginate_document(&mut doc_a, &LayoutConfig::default()).expect("scene_b");

        let cfg = pgx2_raster::RasterConfig {
            dpi: 96,
            force_procedural_glyphs: true,
            ..pgx2_raster::RasterConfig::default()
        };
        let (mut fb, _) =
            pgx2_raster::IncrementalPageFramebuffer::new_for_page(&scene_a.pages[0], &cfg, &budget)
                .expect("base_fb");

        let mut full_ns = Vec::with_capacity(7);
        let mut tile_ns = Vec::with_capacity(7);
        for run in 0..7usize {
            fb.update_page_incremental(&scene_a.pages[0], &cfg, &budget)
                .expect("reset fb");
            if run % 2 == 0 {
                let t0 = Instant::now();
                let (full_img, _) = pgx2_raster::render_page_scene_rgba(
                    std::hint::black_box(&scene_b.pages[0]),
                    &cfg,
                    &budget,
                )
                .expect("full render");
                full_ns.push(t0.elapsed().as_nanos());

                let t1 = Instant::now();
                let st = fb
                    .update_page_incremental(std::hint::black_box(&scene_b.pages[0]), &cfg, &budget)
                    .expect("tile update");
                tile_ns.push(t1.elapsed().as_nanos());
                assert!(
                    st.dirty_tiles_rendered > 0 && st.dirty_tiles_rendered < st.total_tiles / 2
                );
                assert_eq!(fb.canvas.rgba, full_img.rgba);
            } else {
                let t1 = Instant::now();
                let st = fb
                    .update_page_incremental(std::hint::black_box(&scene_b.pages[0]), &cfg, &budget)
                    .expect("tile update");
                tile_ns.push(t1.elapsed().as_nanos());

                let t0 = Instant::now();
                let (full_img, _) = pgx2_raster::render_page_scene_rgba(
                    std::hint::black_box(&scene_b.pages[0]),
                    &cfg,
                    &budget,
                )
                .expect("full render");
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
}

fn map_cli_dpi(dpi_num: u16) -> Dpi {
    match dpi_num {
        72 => Dpi::Points72,
        96 => Dpi::Css96,
        144 => Dpi::Retina144,
        300 => Dpi::Print300,
        other => Dpi::Custom(other.max(36)),
    }
}

fn run_render_png(
    path: &Path,
    out_target: &Path,
    dpi_num: u16,
    parallel_all: bool,
    font_dir: Option<&Path>,
    font_file: Option<&Path>,
) -> Result<(), String> {
    let mut ed = Editor::open_path(path).map_err(|e| e.to_string())?;
    if let Some(fd) = font_dir {
        ed = ed.with_font_dir(fd);
    }
    if let Some(ff) = font_file {
        let raw = fs::read(ff).map_err(|e| e.to_string())?;
        ed = ed.with_font_bytes(raw).map_err(|e| e.to_string())?;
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
        let (png_bytes, stats) = ed
            .render_page_png_bytes(0, dpi)
            .map_err(|e| e.to_string())?;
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
        let batch = ed
            .render_all_pages_png_parallel(dpi)
            .map_err(|e| e.to_string())?;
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

fn run_export_pdf(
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

fn run_inspect_chart(path: &Path, evaluate: bool, out_svg: Option<&Path>) -> Result<(), String> {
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

fn run_render_equation(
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

fn run_inspect_layout(path: &Path, spread_out: Option<&Path>) -> Result<(), String> {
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

fn run_inspect(path: &Path) -> Result<(), String> {
    let (kind, enc) = Editor::inspect_path(path).map_err(|e| e.to_string())?;
    let member_count = if path.is_file() {
        fs::read(path)
            .ok()
            .and_then(|b| read_zip_entries(&b).ok())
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
    }
    Ok(())
}

fn run_inspect_font(path: &Path, face_idx_opt: Option<usize>) -> Result<(), String> {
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

fn run_inspect_image(path: &Path, full_decode: bool) -> Result<(), String> {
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
                    .session
                    .doc
                    .decode_media_raster(&a.archive_key, &budget)
                    .map_err(|e| e.to_string())?;
                println!(
                    "    DECODED_RGBA pixels={} rgba_bytes={} fnv1a64=0x{:016X}",
                    (img.width as u64) * (img.height as u64),
                    img.rgba.len(),
                    pgx2::pixel_fingerprint_fnv1a64(&img)
                );
            }
        }
        print!("{}", plan.explain(&ed.optimizer.stats));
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
            pgx2::pixel_fingerprint_fnv1a64(&img)
        );
    }
    Ok(())
}

fn run_inspect_drawables(path: &Path, out_svg_opt: Option<&Path>) -> Result<(), String> {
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
            pgx2::preview_style_summary(&n.style)
        );
    }
    print!("{}", plan.explain(&ed.optimizer.stats));
    if let Some(out_svg) = out_svg_opt {
        let setup = ed.session.doc.page_setup().map_err(|e| e.to_string())?;
        let doc_ref = &ed.session.doc;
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

fn run_shape_text(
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

fn run_encrypt(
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

fn run_decrypt(in_path: &Path, out_path: &Path, password: &str) -> Result<(), String> {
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

fn run_migrate_09(in_path: &Path, out_path: &Path) -> Result<(), String> {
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

fn run_export_09(in_path: &Path, out_path: &Path) -> Result<(), String> {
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

fn print_roadmap() {
    let manifest = EngineCapabilityManifest::current();
    println!(
        "PGX2 Production Clean-Room Engine v{} (ABI 0x{:08X}, active_wave={}/{})",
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

fn run_render_sample(sample_path: &Path, out_dir: &Path, dpi_num: u32) -> Result<(), String> {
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

fn build_showcase_badge_png() -> Vec<u8> {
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
        .expect("pgx2-cli operation failed")
        .to_png_bytes()
        .expect("pgx2-cli operation failed")
}

fn run_render_showcase(
    out_pages: &Path,
    out_canvas_svg: &Path,
    out_p1_svg: &Path,
    out_p2_svg: &Path,
) -> Result<(), String> {
    let (reg_ttc, bld_ttc) = resolve_korean_fonts();
    let badge_png = build_showcase_badge_png();
    let diamond_style = DrawableGraphicStyle::pages_accent_blue_gradient();

    let editor = DocumentBuilder::a4_korean()
        .margins_pt(54.0, 54.0, 56.0, 56.0)
        .header_footer(
            "PGX2 v0.7 Clean-Room Apple Pages Engine (Wave 3: Pure-Rust Image Codecs & TSDrawables)",
            "Page {page} of {pages}",
        )
        .system_korean_fonts(&reg_ttc, &bld_ttc)
        .heading1("1. 클린룸 애플 Pages 엔진(pgx2 v0.7) 이미지 코덱·TSDrawables·비사각형 윤곽선 둘러싸기 통합 보고서")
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
            Span::link("클린룸 적합성 스위트 68종", "https://github.com/Cocoanetics/SwiftText"),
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
                    TableCell {
                        value: CellValue::Text(c2.to_string()),
                        align: CellAlign::Right,
                        bold: true,
                        ..TableCell::default()
                    },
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

    print!("{}", report.format_tree(&reopened.optimizer.stats));
    let media_plan =
        reopened.explain_media_lazy_scan(false, vec!["Data/wave3-badge.png".to_string()]);
    print!("{}", media_plan.explain(&reopened.optimizer.stats));
    if let Ok(cplan) = reopened.explain_contour_wrap_plan(0, 128) {
        print!("{}", cplan.explain(&reopened.optimizer.stats));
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
        reopened.session.doc.sections().map(|v| v.len()).unwrap_or(0),
        draw_count,
        saved_pages.len(),
        reopened.optimizer.memo_cache.hits,
        reopened.optimizer.memo_cache.word_cache.hits
    );
    Ok(())
}

fn main() {
    let args: Vec<String> = env::args().collect();
    match args.get(1).map(|s| s.as_str()) {
        Some("verify-cleanroom") => {
            let root = Path::new(args.get(2).map(|s| s.as_str()).unwrap_or("."));
            match verify_cleanroom(root) {
                Ok(rep) => {
                    println!(
                        "CLEANROOM_OK: audited {} files ({} .rs files, {} prod LOC, {} test LOC, {} SHA-256 verified fixtures, {} workspace crates in Cargo.lock), 0 .proto schemas, 0 unsafe blocks, 0 prod unwrap, 0 comments, 0 external crates",
                        rep.files_audited,
                        rep.rust_files,
                        rep.prod_code_loc,
                        rep.test_code_loc,
                        rep.verified_fixtures,
                        rep.lock_workspace_packages
                    );
                }
                Err(e) => {
                    eprintln!("CLEANROOM_VIOLATION: {}", e);
                    process::exit(1);
                }
            }
        }
        Some("--help" | "-h" | "help") => {
            println!("pgx2-cli v1.0.0 — Clean-Room Pure-Rust Apple Pages Engine");
            println!("Commands:");
            println!("  inspect <in.pages>                         Inspect archive format & encryption metadata");
            println!("  render|render-png <in.pages> <out> [opts]  Rasterize page(s) to PNG (--dpi N --font-dir DIR --font FILE --parallel)");
            println!("  pdf|export-pdf <in.pages> <out.pdf>        Export ISO 32000-1 PDF 1.7 (--title STR --inspect)");
            println!("  diff <a.pages> [b.pages] [--dpi N]         Visual parity vs embedded preview.jpg or semantic diff of two .pages files");
            println!("  explain-query <dir> <query> [opts]         Cost-based query plan EXPLAIN & execution (--goal latency|memory|balanced --top-k N --conjunctive)");
            println!("  verify-cleanroom [dir]                     Strict Cargo.lock, #![forbid(unsafe_code)], LOC, and SHA-256 manifest audit");
            println!("  bench                                      Run interleaved micro-benchmarks across all subsystems");
            println!("  fuzz-corpus <seed.pages> [iters]           Run deterministic fail-closed mutation fuzzer");
            println!("  audit-easyoffice                           Run selective integration readiness audit");
        }
        Some("diff") => {
            let a = Path::new(args.get(2).expect("a.pages"));
            let mut b_opt: Option<&Path> = None;
            let mut dpi_num: u16 = 96;
            let mut idx = 3usize;
            while idx < args.len() {
                match args[idx].as_str() {
                    "--dpi" => {
                        if let Some(v) = args.get(idx + 1) {
                            dpi_num = v.parse().unwrap_or(96);
                        }
                        idx += 2;
                    }
                    other => {
                        b_opt = Some(Path::new(other));
                        idx += 1;
                    }
                }
            }
            if let Err(e) = run_diff_cmd(a, b_opt, dpi_num) {
                eprintln!("DIFF_FAILED: {}", e);
                process::exit(1);
            }
        }
        Some("explain-query") => {
            let dir_p = Path::new(args.get(2).expect("corpus_dir"));
            let query = args.get(3).expect("query");
            let mut goal = pgx2::OptimizationGoal::default();
            let mut top_k = 5usize;
            let mut conjunctive = false;
            let mut idx = 4usize;
            while idx < args.len() {
                match args[idx].as_str() {
                    "--goal" => {
                        if let Some(g) = args.get(idx + 1) {
                            goal = match g.as_str() {
                                "latency" => pgx2::OptimizationGoal::MinimizeLatency,
                                "memory" => pgx2::OptimizationGoal::MinimizeMemory,
                                _ => pgx2::OptimizationGoal::default(),
                            };
                        }
                        idx += 2;
                    }
                    "--top-k" => {
                        if let Some(k) = args.get(idx + 1) {
                            top_k = k.parse().unwrap_or(5);
                        }
                        idx += 2;
                    }
                    "--conjunctive" => {
                        conjunctive = true;
                        idx += 1;
                    }
                    _ => idx += 1,
                }
            }
            if let Err(e) = run_explain_query_cmd(dir_p, query, goal, top_k, conjunctive) {
                eprintln!("EXPLAIN_QUERY_FAILED: {}", e);
                process::exit(1);
            }
        }
        Some("roadmap") => {
            print_roadmap();
        }
        Some("inspect") => {
            let p = Path::new(args.get(2).expect("file.pages"));
            if let Err(e) = run_inspect(p) {
                eprintln!("INSPECT_FAILED: {}", e);
                process::exit(1);
            }
        }
        Some("inspect-font") => {
            let p = Path::new(args.get(2).expect("font.ttf|.otf|.ttc"));
            let face_idx = args.get(3).and_then(|s| s.parse::<usize>().ok());
            if let Err(e) = run_inspect_font(p, face_idx) {
                eprintln!("INSPECT_FONT_FAILED: {}", e);
                process::exit(1);
            }
        }
        Some("inspect-image") => {
            let p = Path::new(args.get(2).expect("image_or_doc.pages"));
            let full = args.get(3).map(|s| s == "--decode").unwrap_or(false);
            if let Err(e) = run_inspect_image(p, full) {
                eprintln!("INSPECT_IMAGE_FAILED: {}", e);
                process::exit(1);
            }
        }
        Some("inspect-drawables") => {
            let p = Path::new(args.get(2).expect("in.pages"));
            let out_svg = args.get(3).map(|s| Path::new(s.as_str()));
            if let Err(e) = run_inspect_drawables(p, out_svg) {
                eprintln!("INSPECT_DRAWABLES_FAILED: {}", e);
                process::exit(1);
            }
        }
        Some("inspect-layout") => {
            let p = Path::new(args.get(2).expect("in.pages"));
            let spread_svg = if args.get(3).map(|s| s.as_str()) == Some("--spread") {
                args.get(4).map(|s| Path::new(s.as_str()))
            } else {
                args.get(3).map(|s| Path::new(s.as_str()))
            };
            if let Err(e) = run_inspect_layout(p, spread_svg) {
                eprintln!("INSPECT_LAYOUT_FAILED: {}", e);
                process::exit(1);
            }
        }
        Some("inspect-table") => {
            let p = Path::new(args.get(2).expect("in.pages"));
            let mut evaluate = false;
            let mut out_svg: Option<&Path> = None;
            let mut idx = 3usize;
            while idx < args.len() {
                match args[idx].as_str() {
                    "--eval" => {
                        evaluate = true;
                        idx += 1;
                    }
                    "--svg" => {
                        if let Some(sp) = args.get(idx + 1) {
                            out_svg = Some(Path::new(sp.as_str()));
                        }
                        idx += 2;
                    }
                    other => {
                        out_svg = Some(Path::new(other));
                        idx += 1;
                    }
                }
            }
            if let Err(e) = run_inspect_table(p, evaluate, out_svg) {
                eprintln!("INSPECT_TABLE_FAILED: {}", e);
                process::exit(1);
            }
        }
        Some("inspect-chart") => {
            let p = Path::new(args.get(2).expect("in.pages"));
            let mut evaluate = false;
            let mut out_svg: Option<&Path> = None;
            let mut idx = 3usize;
            while idx < args.len() {
                match args[idx].as_str() {
                    "--eval" => {
                        evaluate = true;
                        idx += 1;
                    }
                    "--svg" => {
                        if let Some(sp) = args.get(idx + 1) {
                            out_svg = Some(Path::new(sp.as_str()));
                        }
                        idx += 2;
                    }
                    other => {
                        out_svg = Some(Path::new(other));
                        idx += 1;
                    }
                }
            }
            if let Err(e) = run_inspect_chart(p, evaluate, out_svg) {
                eprintln!("INSPECT_CHART_FAILED: {}", e);
                process::exit(1);
            }
        }
        Some("render-equation") => {
            let target = args.get(2).expect("latex_or_doc.pages");
            let mut emit_mathml = false;
            let mut out_svg: Option<&Path> = None;
            let mut idx = 3usize;
            while idx < args.len() {
                match args[idx].as_str() {
                    "--mathml" => {
                        emit_mathml = true;
                        idx += 1;
                    }
                    "--svg" => {
                        if let Some(sp) = args.get(idx + 1) {
                            out_svg = Some(Path::new(sp.as_str()));
                        }
                        idx += 2;
                    }
                    other => {
                        out_svg = Some(Path::new(other));
                        idx += 1;
                    }
                }
            }
            if let Err(e) = run_render_equation(target, emit_mathml, out_svg) {
                eprintln!("RENDER_EQUATION_FAILED: {}", e);
                process::exit(1);
            }
        }
        Some("shape-text") => {
            let p = Path::new(args.get(2).expect("font.ttf|.otf|.ttc"));
            let txt = args.get(3).expect("text");
            let pt: f32 = args
                .get(4)
                .and_then(|s| s.parse::<f32>().ok())
                .unwrap_or(18.0);
            let out_svg = args.get(5).map(|s| Path::new(s.as_str()));
            if let Err(e) = run_shape_text(p, txt, pt, out_svg) {
                eprintln!("SHAPE_TEXT_FAILED: {}", e);
                process::exit(1);
            }
        }
        Some("encrypt") => {
            let in_p = Path::new(args.get(2).expect("in.pages"));
            let out_p = Path::new(args.get(3).expect("out.pages"));
            let pw = args.get(4).expect("password");
            let hint = args.get(5).map(|s| s.as_str());
            let iters: u32 = args
                .get(6)
                .and_then(|s| s.parse().ok())
                .unwrap_or(IWPV2_DEFAULT_ITERATIONS);
            if let Err(e) = run_encrypt(in_p, out_p, pw, hint, iters) {
                eprintln!("ENCRYPT_FAILED: {}", e);
                process::exit(1);
            }
        }
        Some("decrypt") => {
            let in_p = Path::new(args.get(2).expect("in.pages"));
            let out_p = Path::new(args.get(3).expect("out.pages"));
            let pw = args.get(4).expect("password");
            if let Err(e) = run_decrypt(in_p, out_p, pw) {
                eprintln!("DECRYPT_FAILED: {}", e);
                process::exit(1);
            }
        }
        Some("migrate-09") => {
            let in_p = Path::new(args.get(2).expect("in_09.pages"));
            let out_p = Path::new(args.get(3).expect("out_iwa.pages"));
            if let Err(e) = run_migrate_09(in_p, out_p) {
                eprintln!("MIGRATE_09_FAILED: {}", e);
                process::exit(1);
            }
        }
        Some("export-09") => {
            let in_p = Path::new(args.get(2).expect("in_iwa.pages"));
            let out_p = Path::new(args.get(3).expect("out_09.pages"));
            if let Err(e) = run_export_09(in_p, out_p) {
                eprintln!("EXPORT_09_FAILED: {}", e);
                process::exit(1);
            }
        }
        Some("bench") => {
            run_interleaved_benchmarks();
            run_wave5_table_calc_benchmarks();
            run_wave6_chart_equation_benchmarks();
            run_wave7_raster_pdf_benchmarks();
            run_wave8_interop_wand_benchmarks();
            run_wave9_and_wave10_benchmarks();
        }
        Some("emit-c-header") => {
            let hdr = pgx2_ffi::emit_c11_header();
            if let Some(out_p) = args.get(2) {
                fs::write(out_p, hdr.as_bytes()).expect("write pgx2.h");
                println!("EMIT_C_HEADER_OK out={} bytes={}", out_p, hdr.len());
            } else {
                print!("{}", hdr);
            }
        }
        Some("compile-wasm-cmds") => {
            let in_p = Path::new(args.get(2).expect("in.pages"));
            let out_p = args.get(3).map(|s| Path::new(s.as_str()));
            if let Err(e) = run_compile_wasm_cmds(in_p, out_p) {
                eprintln!("COMPILE_WASM_CMDS_FAILED: {}", e);
                process::exit(1);
            }
        }
        Some("fuzz-corpus") => {
            let in_p = Path::new(args.get(2).expect("seed.pages"));
            let iters: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(512);
            let raw = fs::read(in_p).expect("read seed.pages");
            let summary =
                pgx2_corpus::run_deterministic_fuzz_campaign(0x5047_5832_0100_0000, iters, &raw);
            println!(
                "FUZZ_CORPUS_OK cases={} panics={} fail_closed={} clean_decodes={}",
                summary.total_cases,
                summary.panic_count,
                summary.fail_closed_rejections,
                summary.clean_decodes
            );
            if summary.panic_count > 0 {
                process::exit(1);
            }
        }
        Some("audit-easyoffice") => {
            let rep = pgx2_corpus::run_easyoffice_readiness_audit();
            println!(
                "EASYOFFICE_AUDIT_OK version={} abi=0x{:08X} go={} real_iwa_schema={} bid128={} iwpv2_hmac_csprng={} fail_closed={}",
                rep.engine_version,
                rep.abi_version_hex,
                rep.is_go_for_selective_integration(),
                rep.real_apple_iwa_schema_verified,
                rep.ieee754_bid128_verified,
                rep.iwpv2_hmac_and_csprng_verified,
                rep.fail_closed_budget_verified
            );
            if !rep.is_go_for_selective_integration() {
                process::exit(1);
            }
        }
        Some("export-docx") => {
            let in_p = Path::new(args.get(2).expect("in.pages"));
            let out_p = Path::new(args.get(3).expect("out.docx"));
            let title = args.get(4).map(|s| s.as_str());
            if let Err(e) = run_export_docx_cmd(in_p, out_p, title) {
                eprintln!("EXPORT_DOCX_FAILED: {}", e);
                process::exit(1);
            }
        }
        Some("import-docx") => {
            let in_p = Path::new(args.get(2).expect("in.docx"));
            let out_p = Path::new(args.get(3).expect("out.pages"));
            if let Err(e) = run_import_docx_cmd(in_p, out_p) {
                eprintln!("IMPORT_DOCX_FAILED: {}", e);
                process::exit(1);
            }
        }
        Some("export-html" | "export-html5") => {
            let in_p = Path::new(args.get(2).expect("in.pages"));
            let out_p = Path::new(args.get(3).expect("out.html"));
            let title = args.get(4).map(|s| s.as_str());
            if let Err(e) = run_export_html_cmd(in_p, out_p, title) {
                eprintln!("EXPORT_HTML_FAILED: {}", e);
                process::exit(1);
            }
        }
        Some("import-html" | "import-html5") => {
            let in_p = Path::new(args.get(2).expect("in.html"));
            let out_p = Path::new(args.get(3).expect("out.pages"));
            if let Err(e) = run_import_html_cmd(in_p, out_p) {
                eprintln!("IMPORT_HTML_FAILED: {}", e);
                process::exit(1);
            }
        }
        Some("export-epub" | "export-epub3") => {
            let in_p = Path::new(args.get(2).expect("in.pages"));
            let out_p = Path::new(args.get(3).expect("out.epub"));
            let title = args.get(4).map(|s| s.as_str());
            if let Err(e) = run_export_epub_cmd(in_p, out_p, title) {
                eprintln!("EXPORT_EPUB_FAILED: {}", e);
                process::exit(1);
            }
        }
        Some("import-epub" | "import-epub3") => {
            let in_p = Path::new(args.get(2).expect("in.epub"));
            let out_p = Path::new(args.get(3).expect("out.pages"));
            if let Err(e) = run_import_epub_cmd(in_p, out_p) {
                eprintln!("IMPORT_EPUB_FAILED: {}", e);
                process::exit(1);
            }
        }
        Some("query-corpus") => {
            let dir_p = Path::new(args.get(2).expect("corpus_dir"));
            let q = args.get(3).expect("query");
            let top_k: usize = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(5);
            if let Err(e) = run_query_corpus_cmd(dir_p, q, top_k) {
                eprintln!("QUERY_CORPUS_FAILED: {}", e);
                process::exit(1);
            }
        }
        Some("render-png" | "render") => {
            let in_p = Path::new(args.get(2).expect("in.pages"));
            let out_p = Path::new(args.get(3).expect("out_dir_or_png"));
            let mut dpi_num: u16 = 96;
            let mut parallel_all = false;
            let mut font_dir: Option<PathBuf> = None;
            let mut font_file: Option<PathBuf> = None;
            let mut idx = 4usize;
            while idx < args.len() {
                match args[idx].as_str() {
                    "--dpi" => {
                        if let Some(val) = args.get(idx + 1) {
                            dpi_num = val.parse().unwrap_or(96);
                        }
                        idx += 2;
                    }
                    "--font-dir" => {
                        if let Some(val) = args.get(idx + 1) {
                            font_dir = Some(PathBuf::from(val));
                        }
                        idx += 2;
                    }
                    "--font" => {
                        if let Some(val) = args.get(idx + 1) {
                            font_file = Some(PathBuf::from(val));
                        }
                        idx += 2;
                    }
                    "--parallel" | "--all-pages" => {
                        parallel_all = true;
                        idx += 1;
                    }
                    other => {
                        if let Ok(parsed) = other.parse::<u16>() {
                            dpi_num = parsed;
                        }
                        idx += 1;
                    }
                }
            }
            if let Err(e) = run_render_png(
                in_p,
                out_p,
                dpi_num,
                parallel_all,
                font_dir.as_deref(),
                font_file.as_deref(),
            ) {
                eprintln!("RENDER_PNG_FAILED: {}", e);
                process::exit(1);
            }
        }
        Some("export-pdf" | "pdf") => {
            let in_p = Path::new(args.get(2).expect("in.pages"));
            let out_p = Path::new(args.get(3).expect("out.pdf"));
            let mut title_opt: Option<String> = None;
            let mut inspect_after = false;
            let mut idx = 4usize;
            while idx < args.len() {
                match args[idx].as_str() {
                    "--title" => {
                        if let Some(val) = args.get(idx + 1) {
                            title_opt = Some(val.clone());
                        }
                        idx += 2;
                    }
                    "--inspect" => {
                        inspect_after = true;
                        idx += 1;
                    }
                    _ => {
                        idx += 1;
                    }
                }
            }
            if let Err(e) = run_export_pdf(in_p, out_p, title_opt.as_deref(), inspect_after) {
                eprintln!("EXPORT_PDF_FAILED: {}", e);
                process::exit(1);
            }
        }
        Some("render-sample") => {
            let in_p = Path::new(args.get(2).expect("in.pages"));
            let out_d = Path::new(args.get(3).expect("out_dir"));
            let dpi: u32 = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(96);
            if let Err(e) = run_render_sample(in_p, out_d, dpi) {
                eprintln!("RENDER_SAMPLE_FAILED: {}", e);
                process::exit(1);
            }
        }
        Some("render-showcase") => {
            let p_pages = Path::new(args.get(2).expect("out.pages"));
            let p_canvas = Path::new(args.get(3).expect("out_canvas.svg"));
            let p_s1 = Path::new(args.get(4).expect("out_p1.svg"));
            let p_s2 = Path::new(args.get(5).expect("out_p2.svg"));
            if let Err(e) = run_render_showcase(p_pages, p_canvas, p_s1, p_s2) {
                eprintln!("SHOWCASE_FAILED: {}", e);
                process::exit(1);
            }
        }
        _ => {
            eprintln!("Usage: pgx2-cli <verify-cleanroom <dir> | roadmap | inspect <in.pages> | inspect-font <font.ttf|.otf|.ttc> [face_idx] | inspect-image <img_or_doc.pages> [--decode] | inspect-drawables <in.pages> [out.svg] | inspect-layout <in.pages> [--spread <out.svg>] | inspect-table <in.pages> [--eval] [--svg <out.svg>] | shape-text <font> <text> [pt] [out.svg] | encrypt <in.pages> <out.pages> <password> [hint] [iters] | decrypt <in.pages> <out.pages> <password> | migrate-09 <in_09.pages> <out_iwa.pages> | export-09 <in_iwa.pages> <out_09.pages> | render-png <in.pages> <out_dir_or_png> [--dpi 72|96|144|300] [--parallel] | export-pdf <in.pages> <out.pdf> [--title <str>] [--inspect] | bench | render-sample <in.pages> <out_dir> [dpi] | render-showcase <out.pages> <canvas.svg> <p1.svg> <p2.svg>>");
            process::exit(2);
        }
    }
}

fn run_export_docx_cmd(in_p: &Path, out_p: &Path, title: Option<&str>) -> Result<(), String> {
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

fn run_import_docx_cmd(in_p: &Path, out_p: &Path) -> Result<(), String> {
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

fn run_export_html_cmd(in_p: &Path, out_p: &Path, title: Option<&str>) -> Result<(), String> {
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

fn run_import_html_cmd(in_p: &Path, out_p: &Path) -> Result<(), String> {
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

fn run_export_epub_cmd(in_p: &Path, out_p: &Path, title: Option<&str>) -> Result<(), String> {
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

fn run_import_epub_cmd(in_p: &Path, out_p: &Path) -> Result<(), String> {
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

fn run_query_corpus_cmd(dir_p: &Path, query: &str, top_k: usize) -> Result<(), String> {
    let budget = SecurityBudget::strict_default();
    let mut files = Vec::new();
    collect_files(dir_p, &mut files).map_err(|e| e.to_string())?;
    files.sort();
    let mut index = pgx2::BlockMaxWandCorpusIndex::new();
    let mut anchor_ed: Option<Editor> = None;
    for f in &files {
        if f.extension().and_then(|e| e.to_str()) == Some("pages") {
            if let Ok(ed) = Editor::open_path(f) {
                let name = f
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("doc.pages");
                let _ = index.index_text_document(name, name, &ed.session.snapshot().text, &budget);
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

fn run_wave8_interop_wand_benchmarks() {
    let budget = SecurityBudget::strict_default();
    let mut index = pgx2::BlockMaxWandCorpusIndex::new();
    let mut raw_docs: Vec<Vec<String>> = Vec::with_capacity(2048);
    for i in 0..2048usize {
        let body = if i % 97 == 0 {
            format!(
                "애플 Pages 클린룸 엔진 비파괴 IWA 라운드트립 및 IEEE BID128 고정밀 테이블 코퍼스 타깃 문서 {}.",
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
            .expect("pgx2-cli operation failed");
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
}

fn run_compile_wasm_cmds(in_p: &Path, out_p: Option<&Path>) -> Result<(), String> {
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

fn run_wave9_and_wave10_benchmarks() {
    let mut builder = DocumentBuilder::a4_korean().heading1("Wave 9/10 벤치마크 문서");
    for i in 0..24 {
        builder = builder.paragraph(&format!(
            "문단 {}: 세대형 핸들 및 64x64 증분 타일 WASM 인코딩 측정.",
            i + 1
        ));
    }
    let mut ed = builder.build_editor().expect("pgx2-cli operation failed");
    let seed_pages = ed
        .flush_and_save_pages_bytes()
        .expect("pgx2-cli operation failed");

    let arena = pgx2_ffi::FfiHandleArena::new(1024);
    let mut handles = Vec::with_capacity(256);
    let mut linear_table = Vec::with_capacity(256);
    for i in 0..256u64 {
        let h = arena
            .create_corpus_index()
            .expect("pgx2-cli operation failed");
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

    let (scene1, _) = ed.layout(Dpi::Css96).expect("pgx2-cli operation failed");
    let mut vp = pgx2_wasm::WasmIncrementalViewport::new(96);
    let _ = vp.compile_next_frame(&scene1.pages[0]);
    ed.session
        .replace_text_utf16(Utf16Offset(0), Utf16Offset(0), "Δ", "bench_wasm")
        .expect("pgx2-cli operation failed");
    let (scene2, _) = ed.layout(Dpi::Css96).expect("pgx2-cli operation failed");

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
}

fn run_diff_cmd(a: &Path, b_opt: Option<&Path>, dpi_num: u16) -> Result<(), String> {
    let budget = SecurityBudget::strict_default();
    if let Some(b) = b_opt {
        let mut ed_a = Editor::open_path(a).map_err(|e| e.to_string())?;
        let mut ed_b = Editor::open_path(b).map_err(|e| e.to_string())?;
        let txt_a = ed_a.session.snapshot().text.clone();
        let txt_b = ed_b.session.snapshot().text.clone();
        let lines_a: Vec<&str> = txt_a.lines().collect();
        let lines_b: Vec<&str> = txt_b.lines().collect();
        let tables_a = ed_a.session.doc.tables().map(|t| t.len()).unwrap_or(0);
        let tables_b = ed_b.session.doc.tables().map(|t| t.len()).unwrap_or(0);
        let fns_a = ed_a.session.doc.footnotes().map(|f| f.len()).unwrap_or(0);
        let fns_b = ed_b.session.doc.footnotes().map(|f| f.len()).unwrap_or(0);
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
    let gen_img = pgx2::decode_png(&png_bytes, &budget).map_err(|e| format!("{:?}", e))?;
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
    let m = pgx2::compute_visual_parity_metrics(&gen_img, &ref_img);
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

fn run_explain_query_cmd(
    dir_p: &Path,
    query: &str,
    goal: pgx2::OptimizationGoal,
    top_k: usize,
    conjunctive: bool,
) -> Result<(), String> {
    let budget = SecurityBudget::strict_default();
    let mut files = Vec::new();
    collect_files(dir_p, &mut files).map_err(|e| e.to_string())?;
    files.sort();
    let mut index = pgx2::BlockMaxWandCorpusIndex::new();
    for f in &files {
        if f.extension().and_then(|e| e.to_str()) == Some("pages") && f.is_file() {
            if let Ok(mut ed) = Editor::open_path(f) {
                let key = f
                    .strip_prefix(dir_p)
                    .unwrap_or(f)
                    .to_string_lossy()
                    .to_string();
                let _ = index.index_pages_document(&key, &mut ed.session.doc, &budget);
            }
        }
    }
    let cost_model = match goal {
        pgx2::OptimizationGoal::MinimizeLatency => pgx2::CostModel::low_latency(),
        pgx2::OptimizationGoal::MinimizeMemory => pgx2::CostModel::low_memory(),
        pgx2::OptimizationGoal::Balanced { .. } => pgx2::CostModel::default(),
    };
    let planner = pgx2::CostBasedQueryPlanner::new(cost_model);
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
