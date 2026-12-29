#![forbid(unsafe_code)]

use pgx2::{Editor, PagesBuilder, RenderOptions, SecurityBudget};
use pgx2_corpus::{
    capture_structural_ast_snapshot, compare_structural_ast,
    verify_iwa_structural_roundtrip_editor, verify_structural_ast_roundtrip_editor,
};
use std::path::PathBuf;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf()
}

fn compute_png_ssim_and_diff_pct(png_a: &[u8], png_b: &[u8]) -> (f64, f64) {
    let budget = SecurityBudget::strict_default();
    let img_a = pgx2_image::decode_image(png_a, &budget).expect("decode png_a");
    let img_b = pgx2_image::decode_image(png_b, &budget).expect("decode png_b");
    assert_eq!(img_a.width, img_b.width, "reopened page width mismatch");
    assert_eq!(img_a.height, img_b.height, "reopened page height mismatch");

    let n = (img_a.width as usize) * (img_a.height as usize);
    let mut diff_px = 0usize;
    let mut sum_a = 0.0f64;
    let mut sum_b = 0.0f64;
    let mut sum_aa = 0.0f64;
    let mut sum_bb = 0.0f64;
    let mut sum_ab = 0.0f64;

    for i in 0..n {
        let o = i * 4;
        let ra = img_a.rgba[o];
        let ga = img_a.rgba[o + 1];
        let ba = img_a.rgba[o + 2];
        let rb = img_b.rgba[o];
        let gb = img_b.rgba[o + 1];
        let bb = img_b.rgba[o + 2];
        if ra != rb || ga != gb || ba != bb {
            diff_px += 1;
        }
        let ya = 0.299 * (ra as f64) + 0.587 * (ga as f64) + 0.114 * (ba as f64);
        let yb = 0.299 * (rb as f64) + 0.587 * (gb as f64) + 0.114 * (bb as f64);
        sum_a += ya;
        sum_b += yb;
        sum_aa += ya * ya;
        sum_bb += yb * yb;
        sum_ab += ya * yb;
    }

    let nf = n.max(1) as f64;
    let ma = sum_a / nf;
    let mb = sum_b / nf;
    let va = (sum_aa / nf - ma * ma).max(0.0);
    let vb = (sum_bb / nf - mb * mb).max(0.0);
    let cov = sum_ab / nf - ma * mb;
    let c1 = (0.01 * 255.0_f64).powi(2);
    let c2 = (0.03 * 255.0_f64).powi(2);
    let ssim =
        ((2.0 * ma * mb + c1) * (2.0 * cov + c2)) / ((ma * ma + mb * mb + c1) * (va + vb + c2));
    let diff_pct = (diff_px as f64) * 100.0 / nf;
    (ssim, diff_pct)
}

#[test]
fn untouched_and_post_edit_reopen_preserve_exact_ast_text_and_visual_preview_parity() {
    let budget = SecurityBudget::strict_default();
    let root = repo_root();
    let opts = RenderOptions::default().with_dpi(96);

    let fixtures = [
        "fixtures/samples/sample-content.pages",
        "fixtures/samples/kitchen-sink.pages",
        "fixtures/samples/formatting.pages",
        "fixtures/samples/native_pages/native_korean_typography.pages",
        "fixtures/samples/native_pages/native_wp_korean_table_image.pages",
    ];

    for rel in fixtures {
        let raw = std::fs::read(root.join(rel)).unwrap_or_else(|e| panic!("read {}: {}", rel, e));
        let mut orig = Editor::open_bytes_with_budget(&raw, &budget)
            .unwrap_or_else(|e| panic!("open {}: {}", rel, e));

        let orig_ast = capture_structural_ast_snapshot(&mut orig);
        let orig_text = orig.session().snapshot().text.clone();
        let orig_pngs = orig
            .render_pages_png(&opts)
            .unwrap_or_else(|e| panic!("render orig {}: {}", rel, e));
        assert!(!orig_pngs.is_empty(), "{}: rendered 0 pages", rel);

        let rt_bytes = orig
            .flush_and_save_pages_bytes()
            .unwrap_or_else(|e| panic!("roundtrip save {}: {}", rel, e));
        let mut reopened = Editor::open_bytes_with_budget(&rt_bytes, &budget)
            .unwrap_or_else(|e| panic!("roundtrip reopen {}: {}", rel, e));
        let reopened_ast = capture_structural_ast_snapshot(&mut reopened);
        let ast_diff = compare_structural_ast(&orig_ast, &reopened_ast);
        assert!(
            ast_diff.paragraph_sequence_exact
                && ast_diff.heading_levels_exact
                && ast_diff.tables_exact
                && ast_diff.list_items_exact
                && ast_diff.footnotes_exact
                && ast_diff.hyperlinks_exact
                && ast_diff.comment_count_match,
            "{}: untouched roundtrip AST diff failed: {:?}",
            rel,
            ast_diff
        );
        assert_eq!(
            orig_text,
            reopened.session().snapshot().text,
            "{}: roundtrip text mismatch",
            rel
        );

        let rt_pngs = reopened
            .render_pages_png(&opts)
            .unwrap_or_else(|e| panic!("render reopened {}: {}", rel, e));
        assert_eq!(
            orig_pngs.len(),
            rt_pngs.len(),
            "{}: page count mismatch",
            rel
        );
        let (ssim_rt, diff_rt) = compute_png_ssim_and_diff_pct(&orig_pngs[0], &rt_pngs[0]);
        assert!(
            ssim_rt >= 0.9999 && diff_rt <= 0.01,
            "{}: untouched roundtrip visual drift ssim={} diff_pct={}",
            rel,
            ssim_rt,
            diff_rt
        );

        let marker = "[PGX2-REOPEN-EDIT] ";
        reopened
            .batch("r3-reopen-edit", |b| {
                b.insert(0, marker);
            })
            .unwrap_or_else(|e| panic!("edit {}: {}", rel, e));
        let edited_text = reopened.session().snapshot().text.clone();
        assert!(
            edited_text.starts_with(marker),
            "{}: edit marker missing in memory",
            rel
        );
        let edited_mem_pngs = reopened
            .render_pages_png(&opts)
            .unwrap_or_else(|e| panic!("render edited mem {}: {}", rel, e));

        let iwa_rep = verify_iwa_structural_roundtrip_editor(rel, &mut reopened, &budget)
            .unwrap_or_else(|e| panic!("iwa structural roundtrip {}: {}", rel, e));
        assert!(
            iwa_rep.is_valid(),
            "{}: post-edit IWA structural roundtrip failed: {:?}",
            rel,
            iwa_rep
        );

        let ast_post = verify_structural_ast_roundtrip_editor(rel, &mut reopened, &budget)
            .unwrap_or_else(|e| panic!("post-edit AST roundtrip {}: {}", rel, e));
        assert!(
            ast_post.paragraph_sequence_exact
                && ast_post.tables_exact
                && ast_post.footnotes_exact
                && ast_post.hyperlinks_exact,
            "{}: post-edit AST roundtrip failed: {:?}",
            rel,
            ast_post
        );

        let edited_saved = reopened
            .flush_and_save_pages_bytes()
            .unwrap_or_else(|e| panic!("post-edit save {}: {}", rel, e));
        let mut reopened_edited = Editor::open_bytes_with_budget(&edited_saved, &budget)
            .unwrap_or_else(|e| panic!("post-edit reopen {}: {}", rel, e));
        assert_eq!(
            reopened_edited.session().snapshot().text,
            edited_text,
            "{}: post-edit text lost across save->reopen",
            rel
        );
        let edited_reopen_pngs = reopened_edited
            .render_pages_png(&opts)
            .unwrap_or_else(|e| panic!("render reopened edited {}: {}", rel, e));
        assert_eq!(
            edited_mem_pngs.len(),
            edited_reopen_pngs.len(),
            "{}: post-edit page count changed across reopen",
            rel
        );

        let (ssim_edit, diff_edit) =
            compute_png_ssim_and_diff_pct(&edited_mem_pngs[0], &edited_reopen_pngs[0]);
        assert!(
            ssim_edit >= 0.9999 && diff_edit <= 0.01,
            "{}: post-edit reopen visual drift ssim={} diff_pct={}",
            rel,
            ssim_edit,
            diff_edit
        );

        let (_ssim_vs_orig, diff_vs_orig) =
            compute_png_ssim_and_diff_pct(&orig_pngs[0], &edited_reopen_pngs[0]);
        assert!(
            diff_vs_orig > 0.0,
            "{}: post-edit render unexpectedly identical to pre-edit original",
            rel
        );
    }

    let mut synth = PagesBuilder::a4_korean()
        .heading1("Reopen Gate Synthesis")
        .paragraph("Initial paragraph before edit.")
        .build_editor()
        .expect("build synthetic editor")
        .with_system_font_registry();
    synth
        .batch("r3-synth-edit", |b| {
            b.insert(0, "Verified: ");
        })
        .expect("edit synthetic");
    let synth_bytes = synth.flush_and_save_pages_bytes().expect("save synthetic");
    let mut synth_reopen = Editor::open_bytes_with_budget(&synth_bytes, &budget)
        .expect("reopen synthetic")
        .with_system_font_registry();
    assert!(synth_reopen
        .session()
        .snapshot()
        .text
        .starts_with("Verified: Reopen Gate Synthesis"));
    let p_a = synth.render_pages_png(&opts).expect("render synth a");
    let p_b = synth_reopen
        .render_pages_png(&opts)
        .expect("render synth b");
    let (ssim_s, diff_s) = compute_png_ssim_and_diff_pct(&p_a[0], &p_b[0]);
    assert!(
        ssim_s >= 0.9999 && diff_s == 0.0,
        "synthetic reopen drift ssim={} diff_pct={}",
        ssim_s,
        diff_s
    );
}
