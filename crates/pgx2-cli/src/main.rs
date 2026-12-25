#![forbid(unsafe_code)]

//! `pgx2-cli` command-line entrypoint.

mod bench_waves;
mod bench_waves_ext;
mod cleanroom;
mod cmd_ops;

use bench_waves::{run_interleaved_benchmarks, run_wave5_table_calc_benchmarks};
use bench_waves_ext::{
    run_wave6_chart_equation_benchmarks, run_wave7_raster_pdf_benchmarks,
    run_wave8_interop_wand_benchmarks, run_wave9_and_wave10_benchmarks,
};
use cleanroom::verify_cleanroom;
use cmd_ops::*;
use pgx2::IWPV2_DEFAULT_ITERATIONS;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process;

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
            let mut no_system_fonts = false;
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
                    "--no-system-fonts" => {
                        no_system_fonts = true;
                        idx += 1;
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
                no_system_fonts,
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
