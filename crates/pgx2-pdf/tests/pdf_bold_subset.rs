#![forbid(unsafe_code)]

//! Bold CID text must embed its own `/FontFile2` subset instead of reusing the regular one.

use pgx2_contracts::SecurityBudget;
use pgx2_layout::{paginate_document, FpPt, LayoutConfig, PositionedLine, SceneGraph};
use pgx2_model::{PagesDocument, TextAlignment};
use pgx2_pdf::*;
use std::path::PathBuf;

fn font_bytes(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/fonts")
        .join(name);
    std::fs::read(path).expect("bundled test font")
}

fn styled_line(text: &str, y: f32, bold: bool) -> PositionedLine {
    let units = text.encode_utf16().count() as u32;
    PositionedLine {
        text: text.to_string(),
        utf16_start: 0,
        utf16_end: units,
        x: FpPt::from_f32(60.0),
        y: FpPt::from_f32(y),
        baseline_y: FpPt::from_f32(y + 12.0),
        width: FpPt::from_f32(180.0),
        target_width: FpPt::from_f32(450.0),
        height: FpPt::from_f32(16.0),
        font_size: FpPt::from_f32(12.0),
        alignment: TextAlignment::Left,
        bold,
        italic: false,
        underline: false,
        color_hex: "#1e293b".to_string(),
        font_family: "Carlito".to_string(),
        tracked_change_bar_hex: None,
        list_marker: None,
        segments: Vec::new(),
        shaped: None,
    }
}

fn scene_with_regular_and_bold_accents() -> SceneGraph {
    let mut doc = PagesDocument::new_blank_korean_a4("seed").unwrap();
    let mut scene = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();
    scene.pages[0].lines.clear();
    scene.pages[0]
        .lines
        .push(styled_line("café crème", 120.0, false));
    scene.pages[0]
        .lines
        .push(styled_line("naïve façade", 150.0, true));
    scene
}

fn font_file2_refs(pdf: &[u8]) -> Vec<u32> {
    let needle = b"/FontFile2 ";
    let mut refs = Vec::new();
    let mut from = 0usize;
    while let Some(pos) = pdf[from..].windows(needle.len()).position(|w| w == needle) {
        let start = from + pos + needle.len();
        let digits: String = pdf[start..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .map(|&b| b as char)
            .collect();
        refs.push(digits.parse().expect("object number"));
        from = start;
    }
    refs
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

fn export(cfg: &PdfExportConfig) -> Vec<u8> {
    let budget = SecurityBudget::strict_default();
    let scene = scene_with_regular_and_bold_accents();
    let (pdf, stats) = export_scene_to_pdf17(&scene, &[], cfg, &budget).unwrap();
    assert_eq!(stats.page_count, 1);
    let report = Pdf17Inspector::inspect(&pdf, &budget).unwrap();
    assert!(report.extracted_unicode_text.contains("naïve"));
    pdf
}

#[test]
fn bold_cid_text_embeds_a_separate_font_file2_from_the_injected_bold_face() {
    let bold = font_bytes("Carlito-Bold.ttf");
    let cfg = PdfExportConfig {
        compress_streams: false,
        embedded_truetype_font: Some(font_bytes("Carlito-Regular.ttf")),
        ..PdfExportConfig::default()
    };
    let budget = SecurityBudget::strict_default();
    let scene = scene_with_regular_and_bold_accents();
    let (pdf, stats) =
        pgx2_pdf::export_scene_to_pdf17_with_bold_font(&scene, &[], &cfg, Some(&bold), &budget)
            .unwrap();
    assert_eq!(stats.page_count, 1);
    let report = Pdf17Inspector::inspect(&pdf, &budget).unwrap();
    assert!(report.extracted_unicode_text.contains("naïve"));
    let refs = font_file2_refs(&pdf);
    assert_eq!(refs.len(), 2, "one descriptor per CID weight");
    assert_ne!(refs[0], refs[1], "bold must not reuse the regular subset");
    assert!(contains(&pdf, b"/FontWeight 700"));
    assert!(contains(&pdf, b"/FontWeight 400"));
    assert!(
        !contains(&pdf, b"2 Tr"),
        "real bold outlines need no stroking"
    );
}

#[test]
fn bold_subset_uses_bold_outlines_and_advances() {
    let budget = SecurityBudget::strict_default();
    let regular = font_bytes("Carlito-Regular.ttf");
    let bold = font_bytes("Carlito-Bold.ttf");
    let mut table =
        PdfFontTable::with_system_or_injected_fonts(Some(&regular), Some(&bold), &budget);
    assert!(!table.bold_is_synthetic());
    for ch in "éçïÆ".chars() {
        table.intern_unicode_char(ch);
    }
    let (regular_sfnt, regular_widths) = table.build_subset_truetype_sfnt(Some(&regular), &budget);
    let (bold_sfnt, bold_widths) = table.build_bold_subset_truetype_sfnt(&budget);
    assert!(!regular_sfnt.is_empty() && !bold_sfnt.is_empty());
    assert_ne!(regular_sfnt, bold_sfnt);
    assert_eq!(regular_widths.len(), bold_widths.len());
    assert_ne!(
        regular_widths, bold_widths,
        "bold advances come from the bold face"
    );

    let bold_spans = table.segment_and_encode_text("Æ", true, false);
    let regular_spans = table.segment_and_encode_text("Æ", false, false);
    let advance = |spans: &[PdfEncodedSpan]| match spans.first() {
        Some(PdfEncodedSpan::UnicodeCid {
            resource_name,
            advance_1000,
            ..
        }) => (*resource_name, *advance_1000),
        other => panic!("expected a CID span, got {other:?}"),
    };
    let (bold_res, bold_adv) = advance(&bold_spans);
    let (regular_res, regular_adv) = advance(&regular_spans);
    assert_eq!(bold_res, CID_BOLD_RESOURCE);
    assert_eq!(regular_res, CID_REGULAR_RESOURCE);
    let bold_width = bold_widths.iter().find(|w| w.0 == 4).map(|w| w.1 as u32);
    assert_eq!(Some(bold_adv), bold_width);
    assert_ne!(bold_adv, regular_adv);
}

#[test]
fn regular_only_injection_strokes_a_separate_bold_subset_instead_of_mixing_families() {
    let budget = SecurityBudget::strict_default();
    let regular = font_bytes("Carlito-Regular.ttf");
    let table = PdfFontTable::with_system_or_injected_fonts(Some(&regular), None, &budget);
    assert!(table.bold_is_synthetic());

    let cfg = PdfExportConfig {
        compress_streams: false,
        embedded_truetype_font: Some(regular),
        ..PdfExportConfig::default()
    };
    let pdf = export(&cfg);
    let refs = font_file2_refs(&pdf);
    assert_eq!(refs.len(), 2);
    assert_ne!(refs[0], refs[1]);
    assert!(contains(&pdf, b"2 Tr"), "synthetic bold strokes the glyphs");
    assert!(
        contains(&pdf, b"0 Tr"),
        "render mode is reset after the span"
    );
}
