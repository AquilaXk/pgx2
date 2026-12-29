#![forbid(unsafe_code)]

//! `pgx2-cli` command-line entrypoint.

mod bench_waves;
mod bench_waves_ext;
mod cmd_ops;
mod cmd_parity;
mod hygiene;

use bench_waves::{run_interleaved_benchmarks, run_wave5_table_calc_benchmarks};
use bench_waves_ext::{
    run_wave6_chart_equation_benchmarks, run_wave7_raster_pdf_benchmarks,
    run_wave8_interop_wand_benchmarks, run_wave9_and_wave10_benchmarks,
};
use cmd_ops::*;
use cmd_parity::{run_bench_json, run_init_sample, run_render_diff, run_roundtrip, run_validate};
use hygiene::verify_hygiene;
use pgx2_crypto::IWPV2_DEFAULT_ITERATIONS;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process;

fn req_arg<'a>(args: &'a [String], idx: usize, name: &str) -> Result<&'a str, String> {
    args.get(idx)
        .map(String::as_str)
        .ok_or_else(|| format!("missing required argument <{}>", name))
}

fn main() {
    let args: Vec<String> = env::args().collect();
    if let Err(code_msg) = run_cli(&args) {
        if let Some(code_str) = code_msg.strip_prefix("EXIT:") {
            let code = code_str.parse::<i32>().unwrap_or(1);
            process::exit(code);
        }
        eprintln!("{}", code_msg);
        process::exit(1);
    }
}

fn run_cli(args: &[String]) -> Result<(), String> {
    match args.get(1).map(|s| s.as_str()) {
        Some("verify-hygiene") => {
            let root = Path::new(args.get(2).map(|s| s.as_str()).unwrap_or("."));
            match verify_hygiene(root) {
                Ok(rep) => {
                    println!(
                        "HYGIENE_OK: audited {} files ({} .rs files, {} prod LOC, {} test LOC, {} SHA-256 verified manifest entries: {} real docs + {} template + {} dir bundle [{} members] + {} synthetic docs, {} workspace crates in Cargo.lock), 0 .proto schemas, 0 unsafe blocks, 0 prod unwrap, 0 comments, 0 external crates",
                        rep.files_audited,
                        rep.rust_files,
                        rep.prod_code_loc,
                        rep.test_code_loc,
                        rep.verified_fixtures,
                        rep.real_single_docs,
                        rep.real_templates,
                        rep.real_dir_bundles,
                        rep.bundle_member_files,
                        rep.synthetic_docs,
                        rep.lock_workspace_packages
                    );
                    Ok(())
                }
                Err(e) => Err(format!("HYGIENE_VIOLATION: {}", e)),
            }
        }
        Some("init-sample") => {
            let mut out_path = PathBuf::from("sample.pages");
            let mut idx = 2usize;
            while idx < args.len() {
                match args[idx].as_str() {
                    "-o" | "--output" => {
                        if let Some(val) = args.get(idx + 1) {
                            out_path = PathBuf::from(val);
                        }
                        idx += 2;
                    }
                    other => {
                        out_path = PathBuf::from(other);
                        idx += 1;
                    }
                }
            }
            run_init_sample(&out_path).map_err(|e| format!("INIT_SAMPLE_FAILED: {}", e))
        }
        Some("roundtrip") => {
            let in_p = Path::new(req_arg(args, 2, "in.pages")?);
            let out_p = Path::new(req_arg(args, 3, "out.pages")?);
            run_roundtrip(in_p, out_p).map_err(|e| format!("ROUNDTRIP_FAILED: {}", e))
        }
        Some("validate") => {
            let in_p = Path::new(req_arg(args, 2, "in.pages")?);
            let mut strict = false;
            let mut emit_json = false;
            for arg in args.iter().skip(3) {
                match arg.as_str() {
                    "--strict" => strict = true,
                    "--json" => emit_json = true,
                    _ => {}
                }
            }
            run_validate(in_p, strict, emit_json).map_err(|e| format!("VALIDATE_FAILED: {}", e))
        }
        Some("render-diff") => {
            let a_p = Path::new(req_arg(args, 2, "a.png")?);
            let b_p = Path::new(req_arg(args, 3, "b.png")?);
            let mut threshold_opt: Option<f64> = None;
            let mut diff_out: Option<PathBuf> = None;
            let mut idx = 4usize;
            while idx < args.len() {
                match args[idx].as_str() {
                    "--threshold" => {
                        if let Some(val) = args.get(idx + 1) {
                            threshold_opt = val.parse::<f64>().ok();
                        }
                        idx += 2;
                    }
                    "--diff-out" => {
                        if let Some(val) = args.get(idx + 1) {
                            diff_out = Some(PathBuf::from(val));
                        }
                        idx += 2;
                    }
                    _ => idx += 1,
                }
            }
            run_render_diff(a_p, b_p, threshold_opt, diff_out.as_deref())
        }
        Some("--help" | "-h" | "help") => {
            println!("pgx2-cli v1.0.0 — Pure-Rust IWA (.pages) Document Engine");
            println!("Commands:");
            println!("  init-sample [-o <out.pages>]               Generate a rich synthetic multi-feature .pages sample");
            println!("  roundtrip <in.pages> <out.pages>           Losslessly re-serialize a .pages archive");
            println!("  validate <in.pages> [--strict] [--json]    Validate archive structure, layout, tables, charts, and equations");
            println!("  inspect <in.pages>                         Inspect archive format & encryption metadata");
            println!("  render|render-png <in.pages> <out> [opts]  Rasterize page(s) to PNG (--dpi N --font-dir DIR --font FILE --parallel)");
            println!("  render-diff <a.png> <b.png> [opts]         Pixel diff JSON + optional diff PNG (--threshold PCT --diff-out OUT)");
            println!("  pdf|export-pdf <in.pages> <out.pdf>        Export ISO 32000-1 PDF 1.7 (--title STR --inspect)");
            println!("  diff <a.pages> [b.pages] [--dpi N]         Visual parity vs embedded preview.jpg or semantic diff of two .pages files");
            println!("  explain-query <dir> <query> [opts]         Cost-based query plan EXPLAIN & execution (--goal latency|memory|balanced --top-k N --conjunctive)");
            println!("  verify-hygiene [dir]                       Strict Cargo.lock, #![forbid(unsafe_code)], LOC, and SHA-256 manifest audit");
            println!("  bench [--json] [--iterations N]            Run subsystem micro-benchmarks or emit JSON summary");
            println!("  fuzz-corpus <seed.pages> [iters]           Run deterministic fail-closed mutation fuzzer");
            println!("  audit-host-readiness                       Run selective host-integration readiness audit");
            Ok(())
        }
        Some("diff") => {
            let a = Path::new(req_arg(args, 2, "a.pages")?);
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
            run_diff_cmd(a, b_opt, dpi_num).map_err(|e| format!("DIFF_FAILED: {}", e))
        }
        Some("explain-query") => {
            let dir_p = Path::new(req_arg(args, 2, "corpus_dir")?);
            let query = req_arg(args, 3, "query")?;
            let mut goal = pgx2_query::OptimizationGoal::default();
            let mut top_k = 5usize;
            let mut conjunctive = false;
            let mut idx = 4usize;
            while idx < args.len() {
                match args[idx].as_str() {
                    "--goal" => {
                        if let Some(g) = args.get(idx + 1) {
                            goal = match g.as_str() {
                                "latency" => pgx2_query::OptimizationGoal::MinimizeLatency,
                                "memory" => pgx2_query::OptimizationGoal::MinimizeMemory,
                                _ => pgx2_query::OptimizationGoal::default(),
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
            run_explain_query_cmd(dir_p, query, goal, top_k, conjunctive)
                .map_err(|e| format!("EXPLAIN_QUERY_FAILED: {}", e))
        }
        Some("roadmap") => {
            print_roadmap();
            Ok(())
        }
        Some("inspect") => {
            let p = Path::new(req_arg(args, 2, "file.pages")?);
            run_inspect(p).map_err(|e| format!("INSPECT_FAILED: {}", e))
        }
        Some("inspect-font") => {
            let p = Path::new(req_arg(args, 2, "font.ttf|.otf|.ttc")?);
            let face_idx = args.get(3).and_then(|s| s.parse::<usize>().ok());
            run_inspect_font(p, face_idx).map_err(|e| format!("INSPECT_FONT_FAILED: {}", e))
        }
        Some("inspect-image") => {
            let p = Path::new(req_arg(args, 2, "image_or_doc.pages")?);
            let full = args.get(3).map(|s| s == "--decode").unwrap_or(false);
            run_inspect_image(p, full).map_err(|e| format!("INSPECT_IMAGE_FAILED: {}", e))
        }
        Some("inspect-drawables") => {
            let p = Path::new(req_arg(args, 2, "in.pages")?);
            let out_svg = args.get(3).map(|s| Path::new(s.as_str()));
            run_inspect_drawables(p, out_svg)
                .map_err(|e| format!("INSPECT_DRAWABLES_FAILED: {}", e))
        }
        Some("inspect-layout") => {
            let p = Path::new(req_arg(args, 2, "in.pages")?);
            let spread_svg = if args.get(3).map(|s| s.as_str()) == Some("--spread") {
                args.get(4).map(|s| Path::new(s.as_str()))
            } else {
                args.get(3).map(|s| Path::new(s.as_str()))
            };
            run_inspect_layout(p, spread_svg).map_err(|e| format!("INSPECT_LAYOUT_FAILED: {}", e))
        }
        Some("inspect-table") => {
            let p = Path::new(req_arg(args, 2, "in.pages")?);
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
            run_inspect_table(p, evaluate, out_svg)
                .map_err(|e| format!("INSPECT_TABLE_FAILED: {}", e))
        }
        Some("inspect-chart") => {
            let p = Path::new(req_arg(args, 2, "in.pages")?);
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
            run_inspect_chart(p, evaluate, out_svg)
                .map_err(|e| format!("INSPECT_CHART_FAILED: {}", e))
        }
        Some("render-equation") => {
            let target = req_arg(args, 2, "latex_or_doc.pages")?;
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
            run_render_equation(target, emit_mathml, out_svg)
                .map_err(|e| format!("RENDER_EQUATION_FAILED: {}", e))
        }
        Some("shape-text") => {
            let p = Path::new(req_arg(args, 2, "font.ttf|.otf|.ttc")?);
            let txt = req_arg(args, 3, "text")?;
            let pt: f32 = args
                .get(4)
                .and_then(|s| s.parse::<f32>().ok())
                .unwrap_or(18.0);
            let out_svg = args.get(5).map(|s| Path::new(s.as_str()));
            run_shape_text(p, txt, pt, out_svg).map_err(|e| format!("SHAPE_TEXT_FAILED: {}", e))
        }
        Some("encrypt") => {
            let in_p = Path::new(req_arg(args, 2, "in.pages")?);
            let out_p = Path::new(req_arg(args, 3, "out.pages")?);
            let pw = req_arg(args, 4, "password")?;
            let hint = args.get(5).map(|s| s.as_str());
            let iters: u32 = args
                .get(6)
                .and_then(|s| s.parse().ok())
                .unwrap_or(IWPV2_DEFAULT_ITERATIONS);
            run_encrypt(in_p, out_p, pw, hint, iters).map_err(|e| format!("ENCRYPT_FAILED: {}", e))
        }
        Some("decrypt") => {
            let in_p = Path::new(req_arg(args, 2, "in.pages")?);
            let out_p = Path::new(req_arg(args, 3, "out.pages")?);
            let pw = req_arg(args, 4, "password")?;
            run_decrypt(in_p, out_p, pw).map_err(|e| format!("DECRYPT_FAILED: {}", e))
        }
        Some("migrate-09") => {
            let in_p = Path::new(req_arg(args, 2, "in_09.pages")?);
            let out_p = Path::new(req_arg(args, 3, "out_iwa.pages")?);
            run_migrate_09(in_p, out_p).map_err(|e| format!("MIGRATE_09_FAILED: {}", e))
        }
        Some("export-09") => {
            let in_p = Path::new(req_arg(args, 2, "in_iwa.pages")?);
            let out_p = Path::new(req_arg(args, 3, "out_09.pages")?);
            run_export_09(in_p, out_p).map_err(|e| format!("EXPORT_09_FAILED: {}", e))
        }
        Some("bench") => {
            let mut emit_json = false;
            let mut iterations = 5usize;
            let mut in_opt: Option<PathBuf> = None;
            let mut idx = 2usize;
            while idx < args.len() {
                match args[idx].as_str() {
                    "--json" => {
                        emit_json = true;
                        idx += 1;
                    }
                    "--iterations" => {
                        if let Some(val) = args.get(idx + 1) {
                            iterations = val.parse::<usize>().unwrap_or(5);
                        }
                        idx += 2;
                    }
                    other => {
                        in_opt = Some(PathBuf::from(other));
                        idx += 1;
                    }
                }
            }
            if emit_json {
                run_bench_json(in_opt.as_deref(), iterations)
                    .map_err(|e| format!("BENCH_JSON_FAILED: {}", e))
            } else {
                run_interleaved_benchmarks()?;
                run_wave5_table_calc_benchmarks()?;
                run_wave6_chart_equation_benchmarks()?;
                run_wave7_raster_pdf_benchmarks()?;
                run_wave8_interop_wand_benchmarks()?;
                run_wave9_and_wave10_benchmarks()?;
                Ok(())
            }
        }
        Some("emit-c-header") => {
            let hdr = pgx2_ffi::emit_c11_header();
            if let Some(out_p) = args.get(2) {
                fs::write(out_p, hdr.as_bytes()).map_err(|e| format!("write pgx2.h: {}", e))?;
                println!("EMIT_C_HEADER_OK out={} bytes={}", out_p, hdr.len());
            } else {
                print!("{}", hdr);
            }
            Ok(())
        }
        Some("compile-wasm-cmds") => {
            let in_p = Path::new(req_arg(args, 2, "in.pages")?);
            let out_p = args.get(3).map(|s| Path::new(s.as_str()));
            run_compile_wasm_cmds(in_p, out_p)
                .map_err(|e| format!("COMPILE_WASM_CMDS_FAILED: {}", e))
        }
        Some("fuzz-corpus") => {
            let in_p = Path::new(req_arg(args, 2, "seed.pages")?);
            let iters: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(512);
            let raw = fs::read(in_p).map_err(|e| format!("read seed.pages: {}", e))?;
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
                return Err("EXIT:1".to_string());
            }
            Ok(())
        }
        Some("audit-host-readiness") => {
            let rep = pgx2_corpus::run_host_integration_audit();
            println!(
                "HOST_INTEGRATION_AUDIT_OK version={} abi=0x{:08X} go={} real_iwa_schema={} bid128={} iwpv2_hmac_csprng={} fail_closed={}",
                rep.engine_version,
                rep.abi_version_hex,
                rep.is_go_for_selective_integration(),
                rep.real_iwa_schema_verified,
                rep.ieee754_bid128_verified,
                rep.iwpv2_hmac_and_csprng_verified,
                rep.fail_closed_budget_verified
            );
            if !rep.is_go_for_selective_integration() {
                return Err("EXIT:1".to_string());
            }
            Ok(())
        }
        Some("export-docx") => {
            let in_p = Path::new(req_arg(args, 2, "in.pages")?);
            let out_p = Path::new(req_arg(args, 3, "out.docx")?);
            let title = args.get(4).map(|s| s.as_str());
            run_export_docx_cmd(in_p, out_p, title)
                .map_err(|e| format!("EXPORT_DOCX_FAILED: {}", e))
        }
        Some("import-docx") => {
            let in_p = Path::new(req_arg(args, 2, "in.docx")?);
            let out_p = Path::new(req_arg(args, 3, "out.pages")?);
            run_import_docx_cmd(in_p, out_p).map_err(|e| format!("IMPORT_DOCX_FAILED: {}", e))
        }
        Some("export-html" | "export-html5") => {
            let in_p = Path::new(req_arg(args, 2, "in.pages")?);
            let out_p = Path::new(req_arg(args, 3, "out.html")?);
            let title = args.get(4).map(|s| s.as_str());
            run_export_html_cmd(in_p, out_p, title)
                .map_err(|e| format!("EXPORT_HTML_FAILED: {}", e))
        }
        Some("import-html" | "import-html5") => {
            let in_p = Path::new(req_arg(args, 2, "in.html")?);
            let out_p = Path::new(req_arg(args, 3, "out.pages")?);
            run_import_html_cmd(in_p, out_p).map_err(|e| format!("IMPORT_HTML_FAILED: {}", e))
        }
        Some("export-epub" | "export-epub3") => {
            let in_p = Path::new(req_arg(args, 2, "in.pages")?);
            let out_p = Path::new(req_arg(args, 3, "out.epub")?);
            let title = args.get(4).map(|s| s.as_str());
            run_export_epub_cmd(in_p, out_p, title)
                .map_err(|e| format!("EXPORT_EPUB_FAILED: {}", e))
        }
        Some("import-epub" | "import-epub3") => {
            let in_p = Path::new(req_arg(args, 2, "in.epub")?);
            let out_p = Path::new(req_arg(args, 3, "out.pages")?);
            run_import_epub_cmd(in_p, out_p).map_err(|e| format!("IMPORT_EPUB_FAILED: {}", e))
        }
        Some("query-corpus") => {
            let dir_p = Path::new(req_arg(args, 2, "corpus_dir")?);
            let q = req_arg(args, 3, "query")?;
            let top_k: usize = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(5);
            run_query_corpus_cmd(dir_p, q, top_k).map_err(|e| format!("QUERY_CORPUS_FAILED: {}", e))
        }
        Some("render-png" | "render") => {
            let in_p = Path::new(req_arg(args, 2, "in.pages")?);
            let out_p = Path::new(req_arg(args, 3, "out_dir_or_png")?);
            let mut dpi_f32: f32 = 96.0;
            let mut parallel_all = false;
            let mut font_dir: Option<PathBuf> = None;
            let mut font_file: Option<PathBuf> = None;
            let mut no_system_fonts = false;
            let mut idx = 4usize;
            while idx < args.len() {
                match args[idx].as_str() {
                    "--dpi" => {
                        if let Some(val) = args.get(idx + 1) {
                            dpi_f32 = val.parse().unwrap_or(96.0);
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
                    "--no-system-fonts" => {
                        no_system_fonts = true;
                        idx += 1;
                    }
                    "--parallel" | "--all-pages" => {
                        parallel_all = true;
                        idx += 1;
                    }
                    other => {
                        if let Ok(parsed) = other.parse::<f32>() {
                            dpi_f32 = parsed;
                        }
                        idx += 1;
                    }
                }
            }
            run_render_png(
                in_p,
                out_p,
                dpi_f32,
                parallel_all,
                font_dir.as_deref(),
                font_file.as_deref(),
                no_system_fonts,
            )
            .map_err(|e| format!("RENDER_PNG_FAILED: {}", e))
        }
        Some("export-pdf" | "pdf") => {
            let in_p = Path::new(req_arg(args, 2, "in.pages")?);
            let out_p = Path::new(req_arg(args, 3, "out.pdf")?);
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
            run_export_pdf(in_p, out_p, title_opt.as_deref(), inspect_after)
                .map_err(|e| format!("EXPORT_PDF_FAILED: {}", e))
        }
        Some("render-sample") => {
            let in_p = Path::new(req_arg(args, 2, "in.pages")?);
            let out_d = Path::new(req_arg(args, 3, "out_dir")?);
            let dpi: u32 = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(96);
            run_render_sample(in_p, out_d, dpi).map_err(|e| format!("RENDER_SAMPLE_FAILED: {}", e))
        }
        Some("render-showcase") => {
            let p_pages = Path::new(req_arg(args, 2, "out.pages")?);
            let p_canvas = Path::new(req_arg(args, 3, "out_canvas.svg")?);
            let p_s1 = Path::new(req_arg(args, 4, "out_p1.svg")?);
            let p_s2 = Path::new(req_arg(args, 5, "out_p2.svg")?);
            run_render_showcase(p_pages, p_canvas, p_s1, p_s2)
                .map_err(|e| format!("SHOWCASE_FAILED: {}", e))
        }
        _ => {
            eprintln!("Usage: pgx2-cli <verify-hygiene <dir> | init-sample [-o <out.pages>] | roundtrip <in.pages> <out.pages> | validate <in.pages> [--strict] [--json] | render-diff <a.png> <b.png> [--threshold <pct>] [--diff-out <out.png>] | roadmap | inspect <in.pages> | render-png <in.pages> <out_dir_or_png> [--dpi 72|96|144|300] [--parallel] | export-pdf <in.pages> <out.pdf> [--title <str>] [--inspect] | bench [--json] [--iterations N]>");
            Err("EXIT:2".to_string())
        }
    }
}
