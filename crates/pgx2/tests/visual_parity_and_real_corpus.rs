#![forbid(unsafe_code)]

//! End-to-end visual parity vs reference viewer previews, real 23-fixture corpus verification,
//! real `.iwpv2` archive decryption, and fluent DX API tests.

use pgx2::prelude::*;
use pgx2::{Dpi, Editor, LayoutConfig, PagesBuilder, PagesDocument, PgxError, RenderOptions};
use pgx2_container::read_zip_entries;
use pgx2_crypto::{decrypt_zip_entries_all, inspect_encrypted_zip_entries, CryptoError};
use pgx2_image::decode_image;
use pgx2_layout::PagePrimitive;
use pgx2_raster::{
    compute_visual_parity_metrics, render_page_scene_rgba, resize_rgba_bilinear, RasterConfig,
};
use std::fs;
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf()
}

fn load_preview_rgba(sample_path: &Path) -> Option<pgx2_image::RasterImage> {
    let budget = SecurityBudget::strict_default();
    if sample_path.is_dir() {
        for cand in ["preview.jpg", "QuickLook/Preview.jpg", "preview-web.jpg"] {
            let p = sample_path.join(cand);
            if let Ok(bytes) = fs::read(&p) {
                if let Ok(img) = decode_image(&bytes, &budget) {
                    return Some(img);
                }
            }
        }
        return None;
    }
    let bytes = fs::read(sample_path).ok()?;
    let entries = read_zip_entries(&bytes).ok()?;
    for cand in ["preview.jpg", "QuickLook/Preview.jpg", "preview-web.jpg"] {
        if let Some((_, data)) = entries.iter().find(|(n, _)| n == cand) {
            if let Ok(img) = decode_image(data, &budget) {
                return Some(img);
            }
        }
    }
    None
}

fn render_first_page_live(
    sample_path: &Path,
    dpi: Dpi,
) -> (pgx2_image::RasterImage, pgx2::SceneGraph) {
    let mut ed = Editor::open_path(sample_path).expect("open real sample");
    let (scene, _) = ed.layout(dpi).expect("layout real sample");
    assert!(!scene.pages.is_empty(), "expected >= 1 laid-out page");
    let rcfg = RasterConfig::with_dpi(dpi.ppi() as u32);
    let budget = SecurityBudget::strict_default();
    let (img, stats) = render_page_scene_rgba(&scene.pages[0], &rcfg, &budget).expect("rasterize");
    assert!(stats.width_px > 0 && stats.height_px > 0);
    (img, scene)
}

#[test]
fn visual_parity_against_real_apple_pages_previews() {
    let root = repo_root();
    let cases: &[(&str, f64, f64, f64)] = &[
        ("fixtures/samples/sample-content.pages", 0.98, 0.45, 2.0),
        ("fixtures/samples/swifttext_Sample.pages", 0.97, 0.35, 3.0),
        ("fixtures/samples/emoji.pages", 0.96, 0.20, 3.0),
        ("fixtures/samples/formatting.pages", 0.78, 0.18, 12.0),
        ("fixtures/samples/kitchen-sink.pages", 0.68, 0.14, 18.0),
        (
            "fixtures/samples/native_pages/native_wp_korean_table_image.pages",
            0.88,
            0.60,
            8.0,
        ),
        (
            "fixtures/samples/native_pages/native_page_layout.pages",
            0.94,
            0.45,
            4.0,
        ),
        (
            "fixtures/samples/native_pages/native_dir_bundle.pages",
            0.88,
            0.60,
            8.0,
        ),
    ];

    let reg_loaded = LayoutConfig::with_system_fonts().font_registry.is_some();
    for &(rel, min_ssim, min_iou, max_mae) in cases {
        let p = root.join(rel);
        assert!(p.exists(), "missing sample fixture: {}", rel);
        let ref_img = load_preview_rgba(&p).expect("fixture has embedded preview.jpg");
        let (live_img, _) = render_first_page_live(&p, Dpi::Css96);
        let resized_live = resize_rgba_bilinear(&live_img, ref_img.width, ref_img.height);
        let m = compute_visual_parity_metrics(&resized_live, &ref_img);
        assert!(m.window_ssim_8x8.is_finite() && m.mae_rgb.is_finite() && m.ink_iou.is_finite());
        let (eff_ssim, eff_iou, eff_mae) = if reg_loaded {
            if cfg!(target_os = "macos") {
                (min_ssim, min_iou, max_mae)
            } else {
                (
                    min_ssim.min(0.84),
                    (min_iou * 0.40).min(0.10),
                    max_mae.max(10.0),
                )
            }
        } else {
            (
                (min_ssim * 0.75).min(0.60),
                (min_iou * 0.40).min(0.08),
                max_mae * 2.0,
            )
        };
        assert!(
            m.window_ssim_8x8 >= eff_ssim,
            "{}: SSIM8 {:.4} < {:.4} (MAE={:.2}, InkIoU={:.4})",
            rel,
            m.window_ssim_8x8,
            eff_ssim,
            m.mae_rgb,
            m.ink_iou
        );
        assert!(
            m.ink_iou >= eff_iou,
            "{}: InkIoU {:.4} < {:.4} (SSIM8={:.4}, MAE={:.2})",
            rel,
            m.ink_iou,
            eff_iou,
            m.window_ssim_8x8,
            m.mae_rgb
        );
        assert!(
            m.mae_rgb <= eff_mae,
            "{}: MAE {:.2} > {:.2} (SSIM8={:.4}, InkIoU={:.4})",
            rel,
            m.mae_rgb,
            eff_mae,
            m.window_ssim_8x8,
            m.ink_iou
        );
    }
}

#[test]
fn sample_content_page_break_and_zero_footnote_overlap() {
    let root = repo_root();
    let p = root.join("fixtures/samples/sample-content.pages");
    let (_, scene) = render_first_page_live(&p, Dpi::Css96);
    assert!(
        scene.pages.len() >= 2,
        "sample-content must paginate into >= 2 pages"
    );

    let p1_text: String = scene.pages[0]
        .lines
        .iter()
        .map(|l| l.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        p1_text.contains("Table of Contents"),
        "page 1 must contain Table of Contents, got: {}",
        p1_text
    );
    assert!(
        !p1_text.contains("Sample Content"),
        "page 1 must not bleed post-page-break body content, got: {}",
        p1_text
    );

    for (pi, page) in scene.pages.iter().enumerate() {
        let mut max_body_bottom = i32::MIN;
        let mut min_fn_top = i32::MAX;
        for ln in &page.lines {
            let is_fn = ln.font_size.0 <= 640 && ln.y.0 > page.height.0 / 2;
            if is_fn {
                min_fn_top = min_fn_top.min(ln.y.0);
            } else if !ln.text.trim().is_empty() {
                max_body_bottom = max_body_bottom.max(ln.y.0 + ln.height.0);
            }
        }
        if min_fn_top < i32::MAX && max_body_bottom > i32::MIN {
            assert!(
                max_body_bottom <= min_fn_top,
                "page {} body bottom {} overlaps footnote top {}",
                pi + 1,
                max_body_bottom,
                min_fn_top
            );
        }
    }
}

#[test]
fn formatting_sample_renders_rules_footnotes_code_fills_and_tracked_changes() {
    let root = repo_root();
    let p = root.join("fixtures/samples/formatting.pages");
    let (_, scene) = render_first_page_live(&p, Dpi::Css96);
    assert!(!scene.pages.is_empty());

    let p1 = &scene.pages[0];
    let has_rule = p1
        .primitives
        .iter()
        .any(|pr| matches!(pr, PagePrimitive::HorizontalRule { .. }));
    assert!(
        has_rule,
        "formatting.pages Page 1 must include Heading 3 HorizontalRule"
    );

    let has_footnote_line = p1.lines.iter().any(|l| l.text.contains("What about it"));
    assert!(
        has_footnote_line,
        "formatting.pages Page 1 must render bottom footnote text"
    );

    let mut max_body_bottom = i32::MIN;
    let mut min_fn_top = i32::MAX;
    for ln in &p1.lines {
        if ln.text.contains("What about it") {
            min_fn_top = min_fn_top.min(ln.y.0);
        } else if !ln.text.trim().is_empty() {
            max_body_bottom = max_body_bottom.max(ln.y.0 + ln.height.0);
        }
    }
    assert!(
        max_body_bottom <= min_fn_top,
        "formatting.pages Page 1 body bottom {} must not overlap footnote top {}",
        max_body_bottom,
        min_fn_top
    );

    let any_tracked_bar = scene
        .pages
        .iter()
        .flat_map(|pg| pg.lines.iter())
        .any(|l| l.tracked_change_bar_hex.is_some());
    assert!(
        any_tracked_bar,
        "formatting.pages must emit tracked-change indicators"
    );

    let all_segs: Vec<_> = scene
        .pages
        .iter()
        .flat_map(|pg| pg.lines.iter())
        .flat_map(|l| l.segments.iter())
        .collect();
    assert!(
        all_segs.iter().any(|s| s.bold),
        "formatting.pages must preserve bold runs"
    );
    assert!(
        all_segs.iter().any(|s| s.italic),
        "formatting.pages must preserve italic runs"
    );
    assert!(
        all_segs.iter().any(|s| s.underline),
        "formatting.pages must preserve underline runs"
    );
    assert!(
        all_segs.iter().any(|s| s.strikethrough),
        "formatting.pages must preserve strikethrough runs"
    );
    assert!(
        all_segs.iter().any(|s| s.superscript),
        "formatting.pages must preserve superscript footnote anchors"
    );

    let ks_path = root.join("fixtures/samples/kitchen-sink.pages");
    let (_, ks_scene) = render_first_page_live(&ks_path, Dpi::Css96);
    let ks_has_rule = ks_scene
        .pages
        .iter()
        .flat_map(|pg| pg.primitives.iter())
        .any(|pr| matches!(pr, PagePrimitive::HorizontalRule { .. }));
    let ks_has_list = ks_scene
        .pages
        .iter()
        .flat_map(|pg| pg.lines.iter())
        .any(|l| l.list_marker.is_some());
    assert!(
        ks_has_rule,
        "kitchen-sink.pages must emit Heading 3 HorizontalRule"
    );
    assert!(
        ks_has_list,
        "kitchen-sink.pages must emit list bullet/number markers"
    );
}

#[test]
fn emoji_sample_renders_color_pixels_in_png_and_pdf() {
    let root = repo_root();
    let p = root.join("fixtures/samples/emoji.pages");
    let (img, _) = render_first_page_live(&p, Dpi::Css96);
    let ink_pixels = img
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[3] > 200 && (px[0] < 245 || px[1] < 245 || px[2] < 245))
        .count();
    assert!(
        ink_pixels >= 80,
        "emoji.pages must render visible foreground ink on all platforms (found {})",
        ink_pixels
    );
    if cfg!(target_os = "macos") {
        let chromatic_pixels = img
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| {
                let hi = px[0].max(px[1]).max(px[2]);
                let lo = px[0].min(px[1]).min(px[2]);
                px[3] > 200 && (hi - lo) >= 40
            })
            .count();
        assert!(
            chromatic_pixels >= 80,
            "emoji.pages must render full-color emoji pixels (found {})",
            chromatic_pixels
        );
    }

    let mut ed = Editor::open_path(&p).expect("open emoji.pages");
    let (pdf_bytes, _, _) = ed.export_pdf_bytes(Some("Emoji")).expect("export pdf");
    assert!(pdf_bytes.starts_with(b"%PDF-1.7\n"));
    let pdf_str = String::from_utf8_lossy(&pdf_bytes);
    assert!(pdf_str.contains("%%EOF"));
    if cfg!(target_os = "macos") {
        assert!(
            pdf_str.contains("/Subtype /Image"),
            "emoji PDF must embed color sbix emoji image XObject"
        );
    }
}

#[test]
fn native_korean_table_image_and_page_layout_render_assets_and_shapes() {
    let root = repo_root();
    let wp_path = root.join("fixtures/samples/native_pages/native_wp_korean_table_image.pages");
    let (wp_img, wp_scene) = render_first_page_live(&wp_path, Dpi::Css96);
    assert!(
        !wp_scene.pages[0].raw_media_assets.is_empty(),
        "embedded Data/ PNG must load"
    );
    let colorful = wp_img
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| {
            let hi = px[0].max(px[1]).max(px[2]);
            let lo = px[0].min(px[1]).min(px[2]);
            px[3] > 200 && (hi - lo) >= 60
        })
        .count();
    assert!(
        colorful > 5000,
        "native_wp_korean_table_image must paint multi-color embedded Data/ PNG chart (found {})",
        colorful
    );
    let has_callout = wp_scene.pages[0].primitives.iter().any(|pr| {
        matches!(
            pr,
            PagePrimitive::FloatingShapeBox { lines, .. }
                if lines.iter().any(|l| l.text.contains("Callout"))
        )
    });
    assert!(
        has_callout,
        "native_wp_korean_table_image must render Callout Shape text"
    );

    let wp_table_texts: String = wp_scene.pages[0]
        .primitives
        .iter()
        .filter_map(|pr| match pr {
            PagePrimitive::TableSlice { rows, .. } => Some(
                rows.iter()
                    .flat_map(|r| r.cells.iter().map(|c| c.display.as_str()))
                    .collect::<Vec<_>>()
                    .join(" | "),
            ),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" || ");
    for expected in [
        "Metric",
        "Q1",
        "Q2",
        "Total",
        "Revenue",
        "매출원가",
        "R&D",
        "Summary",
        "4150",
    ] {
        assert!(
            wp_table_texts.contains(expected),
            "native_wp_korean_table_image must render floating table cell {:?}, got: {}",
            expected,
            wp_table_texts
        );
    }

    let pl_path = root.join("fixtures/samples/native_pages/native_page_layout.pages");
    let (_, pl_scene) = render_first_page_live(&pl_path, Dpi::Css96);
    let box_texts: String = pl_scene.pages[0]
        .primitives
        .iter()
        .filter_map(|pr| match pr {
            PagePrimitive::FloatingShapeBox { lines, .. } => Some(
                lines
                    .iter()
                    .map(|l| l.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" "),
            ),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" | ");
    assert!(
        box_texts.contains("Page Layout Mode Fixture"),
        "got: {}",
        box_texts
    );
    assert!(box_texts.contains("Column A"), "got: {}", box_texts);
    assert!(box_texts.contains("Column B"), "got: {}", box_texts);
    assert!(
        box_texts.replace(' ', "").contains("한글텍스트"),
        "got: {}",
        box_texts
    );
}

#[test]
fn apache_tika_tables_page_layout_and_legacy09_render_all_content() {
    let root = repo_root();

    for rel in [
        "fixtures/samples/apache_tika/testPages.pages",
        "fixtures/samples/apache_tika/testPages2013.pages",
    ] {
        let p = root.join(rel);
        let (_, scene) = render_first_page_live(&p, Dpi::Css96);
        let tbl_text: String = scene.pages[0]
            .primitives
            .iter()
            .filter_map(|pr| match pr {
                PagePrimitive::TableSlice { rows, .. } => Some(
                    rows.iter()
                        .flat_map(|r| r.cells.iter().map(|c| c.display.as_str()))
                        .collect::<Vec<_>>()
                        .join(" | "),
                ),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(" || ");
        for expected in [
            "Column one",
            "Column two",
            "Column three",
            "Cell one",
            "Cell five",
            "Cell nine",
        ] {
            assert!(
                tbl_text.contains(expected),
                "{} must render non-empty table cell {:?}, got: {}",
                rel,
                expected,
                tbl_text
            );
        }
    }

    let layout09_path = root.join("fixtures/samples/apache_tika/testPagesLayout.pages");
    let (layout09_img, layout09_scene) = render_first_page_live(&layout09_path, Dpi::Css96);
    let layout09_ink = layout09_img
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[0] < 245 || px[1] < 245 || px[2] < 245)
        .count();
    assert!(
        layout09_ink >= 10_000,
        "testPagesLayout.pages must not render blank (ink_px={})",
        layout09_ink
    );
    let layout09_shapes: String = layout09_scene.pages[0]
        .primitives
        .iter()
        .filter_map(|pr| match pr {
            PagePrimitive::FloatingShapeBox { lines, .. } => Some(
                lines
                    .iter()
                    .map(|l| l.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" "),
            ),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" | ");
    for expected in ["text box 1", "text box 2", "green box", "green circle"] {
        assert!(
            layout09_shapes.contains(expected),
            "testPagesLayout.pages missing shape text {:?}, got: {}",
            expected,
            layout09_shapes
        );
    }
    let layout09_tbl: String = layout09_scene.pages[0]
        .primitives
        .iter()
        .filter_map(|pr| match pr {
            PagePrimitive::TableSlice { rows, .. } => Some(
                rows.iter()
                    .flat_map(|r| r.cells.iter().map(|c| c.display.as_str()))
                    .collect::<Vec<_>>()
                    .join(" | "),
            ),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" || ");
    for expected in ["col1", "col2", "col3", "four", "nine"] {
        assert!(
            layout09_tbl.contains(expected),
            "testPagesLayout.pages missing table cell {:?}, got: {}",
            expected,
            layout09_tbl
        );
    }

    let leg09_path = root.join("fixtures/samples/native_pages/native_wp_legacy09.pages");
    let (leg09_img, leg09_scene) = render_first_page_live(&leg09_path, Dpi::Css96);
    let leg09_colorful = leg09_img
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| {
            let hi = px[0].max(px[1]).max(px[2]);
            let lo = px[0].min(px[1]).min(px[2]);
            px[3] > 200 && (hi - lo) >= 60
        })
        .count();
    assert!(
        leg09_colorful > 5000,
        "native_wp_legacy09.pages must render embedded PNG bar chart (colorful={})",
        leg09_colorful
    );
    let leg09_tbl: String = leg09_scene.pages[0]
        .primitives
        .iter()
        .filter_map(|pr| match pr {
            PagePrimitive::TableSlice { rows, .. } => Some(
                rows.iter()
                    .flat_map(|r| r.cells.iter().map(|c| c.display.as_str()))
                    .collect::<Vec<_>>()
                    .join(" | "),
            ),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" || ");
    for expected in ["Metric", "Revenue", "매출원가", "Summary", "4150"] {
        assert!(
            leg09_tbl.contains(expected),
            "native_wp_legacy09.pages missing floating table cell {:?}, got: {}",
            expected,
            leg09_tbl
        );
    }
    let leg09_callout = leg09_scene.pages[0].primitives.iter().any(|pr| {
        matches!(
            pr,
            PagePrimitive::FloatingShapeBox { lines, .. }
                if lines.iter().any(|l| l.text.contains("Callout"))
        )
    });
    assert!(
        leg09_callout,
        "native_wp_legacy09.pages must render Callout Shape"
    );
}

#[test]
fn real_apple_pages_14_5_iwpv2_decryption_and_tamper_rejection() {
    let root = repo_root();
    let enc_path = root.join("fixtures/samples/native_pages/native_encrypted_pwd.pages");
    let raw = fs::read(&enc_path).expect("read native_encrypted_pwd.pages");
    let entries = read_zip_entries(&raw).expect("read encrypted zip entries");
    let summary = inspect_encrypted_zip_entries(&entries)
        .expect("inspect encrypted")
        .expect("must detect .iwpv2");
    assert_eq!(summary.verifier_version, 2);
    assert_eq!(summary.pbkdf2_iterations, 100_000);
    assert_eq!(summary.password_hint.as_deref(), Some("pgx2"));
    assert!(summary.encrypted_members.len() >= 8);

    let budget = SecurityBudget::strict_default();
    let err_wrong = decrypt_zip_entries_all(&entries, "wrong-password-123", &budget).unwrap_err();
    assert_eq!(err_wrong, CryptoError::InvalidPassword);

    let (decrypted, stats) = decrypt_zip_entries_all(&entries, "pgx2-fixture-pass", &budget)
        .expect("real Pages 14.5 decrypt");
    assert_eq!(stats.decrypted_members, summary.encrypted_members.len());
    assert!(decrypted
        .iter()
        .any(|(n, d)| n == "Index/Document.iwa" && d.starts_with(&[0x00])));
    assert!(decrypted.iter().any(|(n, d)| {
        n == "Metadata/BuildVersionHistory.plist" && String::from_utf8_lossy(d).contains("<?xml")
    }));

    let mut ed = Editor::open_bytes_with_password(&raw, "pgx2-fixture-pass")
        .expect("open encrypted .pages fixture");
    let text = ed.session().snapshot().text.clone();
    assert!(
        !text.trim().is_empty(),
        "decrypted Pages 14.5 body text must be non-empty"
    );
    let (scene, _) = ed
        .layout(Dpi::Css96)
        .expect("layout decrypted Pages 14.5 doc");
    assert!(!scene.pages.is_empty());

    let mut tampered_mac = entries.clone();
    if let Some((_, payload)) = tampered_mac
        .iter_mut()
        .find(|(n, _)| n == "Index/Document.iwa")
    {
        let last = payload.len() - 1;
        payload[last] ^= 0x01;
    }
    assert!(matches!(
        decrypt_zip_entries_all(&tampered_mac, "pgx2-fixture-pass", &budget),
        Err(CryptoError::IntegrityCheckFailed(_))
    ));

    let mut tampered_ct = entries.clone();
    if let Some((_, payload)) = tampered_ct
        .iter_mut()
        .find(|(n, _)| n == "Index/Document.iwa")
    {
        payload[24] ^= 0x80;
    }
    assert!(matches!(
        decrypt_zip_entries_all(&tampered_ct, "pgx2-fixture-pass", &budget),
        Err(CryptoError::IntegrityCheckFailed(_))
    ));
}

#[test]
fn all_apache_tika_and_template_fixtures_open_or_classify_cleanly() {
    let root = repo_root();
    let tika_openable = [
        "fixtures/samples/apache_tika/testPages.pages",
        "fixtures/samples/apache_tika/testPages2013.pages",
        "fixtures/samples/apache_tika/testPagesComments.pages",
        "fixtures/samples/apache_tika/testPagesHeadersFootersAlphaLower.pages",
        "fixtures/samples/apache_tika/testPagesHeadersFootersAlphaUpper.pages",
        "fixtures/samples/apache_tika/testPagesHeadersFootersFootnotes.pages",
        "fixtures/samples/apache_tika/testPagesHeadersFootersRomanLower.pages",
        "fixtures/samples/apache_tika/testPagesHeadersFootersRomanUpper.pages",
        "fixtures/samples/apache_tika/testPagesLayout.pages",
        "fixtures/samples/native_pages/native_wp_legacy09.pages",
        "fixtures/samples/native_pages/native_korean_typography.pages",
    ];
    for rel in tika_openable {
        let p = root.join(rel);
        let mut ed =
            Editor::open_path(&p).unwrap_or_else(|e| panic!("failed to open {}: {}", rel, e));
        let (scene, _) = ed
            .layout(Dpi::Points72)
            .unwrap_or_else(|e| panic!("failed to layout {}: {}", rel, e));
        assert!(!scene.pages.is_empty(), "{} produced 0 pages", rel);
    }

    let budget = SecurityBudget::strict_default();
    let tpl = fs::read(root.join("fixtures/samples/native_pages/native_custom.template"))
        .expect("read native_custom.template");
    let mut ed_tpl = Editor::open_template_bytes(&tpl, &budget).expect("open .template");
    let (scene_tpl, _) = ed_tpl.layout(Dpi::Css96).expect("layout .template");
    assert!(!scene_tpl.pages.is_empty());

    let dir_p = root.join("fixtures/samples/native_pages/native_dir_bundle.pages");
    let mut ed_dir = Editor::open_path(&dir_p).expect("open dir bundle");
    let (scene_dir, _) = ed_dir.layout(Dpi::Css96).expect("layout dir bundle");
    assert!(!scene_dir.pages.is_empty());

    let legacy_enc =
        fs::read(root.join("fixtures/samples/apache_tika/testPagesPwdProtected.pages"))
            .expect("read legacy encrypted fixture");
    assert!(
        Editor::open_bytes(&legacy_enc).is_err(),
        "legacy password-protected package must fail closed without password"
    );
}

#[test]
fn dx_fluent_builder_render_options_and_structured_error_context() {
    let mut doc_ed = PagesBuilder::a4_korean()
        .heading1("PGX2 Fluent DX API Report")
        .paragraph("Pure-Rust engine with Korean 한글 and English typography.")
        .heading2("Quarterly Metrics")
        .paragraph("Revenue reached 2,650 KRW with zero external dependencies.")
        .build_editor()
        .expect("build editor from PagesBuilder");

    let opts = RenderOptions::default().with_dpi(96);
    let pngs = doc_ed
        .render_pages_png(&opts)
        .expect("render png via RenderOptions");
    assert!(!pngs.is_empty());
    assert!(pngs[0].starts_with(b"\x89PNG\r\n\x1a\n"));
    assert!(pngs[0].len() > 500);

    let saved = doc_ed.save_pages_bytes().expect("save builder doc");
    let reopened = PagesDocument::open_zip_bytes(&saved).expect("reopen saved doc");
    let (body_text, _, _) = reopened.body_text_and_runs().expect("read body text");
    assert!(body_text.contains("PGX2 Fluent DX API Report"));

    let bad_err: PgxError = match Editor::open_bytes(b"not a valid pages archive") {
        Ok(_) => panic!("invalid archive must fail closed"),
        Err(e) => e,
    };
    let msg = bad_err.to_string();
    assert!(
        msg.contains("PGX2-") && msg.contains("hint:"),
        "actionable error: {}",
        msg
    );
}

#[test]
fn native_advanced_seven_fixtures_full_iwa_coverage_and_semantics() {
    let root = repo_root();
    let dir = root.join("fixtures/samples/native_pages");
    let budget = SecurityBudget::strict_default();

    for name in [
        "native_advanced_chart.pages",
        "native_advanced_dropcap.pages",
        "native_advanced_equation.pages",
        "native_advanced_image_mask_rotate.pages",
        "native_advanced_merged_table.pages",
        "native_advanced_multicolumn.pages",
        "native_advanced_toc.pages",
    ] {
        let mut doc = PagesDocument::open_path(&dir.join(name)).expect("open advanced fixture");
        let cov = doc.audit_iwa_object_coverage().expect("audit coverage");
        assert_eq!(
            cov.unknown_objects, 0,
            "{} must have 100% IWA coverage (unknown: {:?})",
            name, cov.unknown_types
        );
        let _ = doc.page_setup().expect("page setup");
    }

    let mut chart_doc =
        PagesDocument::open_path(&dir.join("native_advanced_chart.pages")).expect("open chart");
    let charts = chart_doc.charts().expect("decode charts");
    assert_eq!(charts.len(), 2);
    assert!(charts.iter().all(|c| !c.spec.series.is_empty()));
    assert!(charts
        .iter()
        .any(|c| c.spec.title.contains("Quarterly Throughput")));
    assert!(charts
        .iter()
        .any(|c| c.spec.title.contains("Pipeline CPU Share")));

    let mut tbl_doc = PagesDocument::open_path(&dir.join("native_advanced_merged_table.pages"))
        .expect("open merged table");
    let tables = tbl_doc.tables().expect("decode tables");
    assert_eq!(tables.len(), 1);
    assert!(tables[0].cells.values().any(|c| c.col_span >= 2));
    assert!(tables[0].cells.values().any(|c| c.row_span >= 2));

    let mut eq_doc = PagesDocument::open_path(&dir.join("native_advanced_equation.pages"))
        .expect("open equation");
    let eqs = eq_doc.equations().expect("decode equations");
    assert_eq!(eqs.len(), 5);
    for eq in &eqs {
        let ts = eq.typeset(&budget).expect("typeset equation");
        assert!(ts.width_pt > 10.0 && ts.total_height_pt > 6.0);
    }

    let mut mc_ed =
        Editor::open_path(&dir.join("native_advanced_multicolumn.pages")).expect("open mc");
    let (mc_scene, _) = mc_ed.layout(Dpi::Css96).expect("layout mc");
    assert_eq!(mc_scene.pages.len(), 2);

    let mut toc_ed = Editor::open_path(&dir.join("native_advanced_toc.pages")).expect("open toc");
    let (toc_scene, _) = toc_ed.layout(Dpi::Css96).expect("layout toc");
    assert_eq!(toc_scene.toc_entries.len(), 8);
    assert!(!toc_scene
        .toc_entries
        .iter()
        .any(|e| e.display_title.contains("System Architecture")));
    assert!(toc_scene.pages[0]
        .primitives
        .iter()
        .any(|p| matches!(p, PagePrimitive::TocBlockSlice(_))));

    let mut img_doc =
        PagesDocument::open_path(&dir.join("native_advanced_image_mask_rotate.pages"))
            .expect("open image_mask_rotate");
    let dscene = img_doc.drawable_scene().expect("decode drawable scene");
    assert!(dscene.nodes.len() >= 3);
}
