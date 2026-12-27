#![forbid(unsafe_code)]

//! Wave 2 PDF 1.7 fidelity parity tests covering per-family TrueType CIDFontType2 embedding,
//! shaped `TJ` kerning, unified `TableCellVisualStyle` rendering, Type 3 multi-stop gradients,
//! `FloatingShapeBox` bezier/arrows/1D lines, shadows/reflections, measured highlight widths,
//! hierarchical `/Outlines`, comment `/Annot /Subtype /Text`, and byte-reproducibility.

use pgx2_contracts::{Q26Pt, SecurityBudget};
use pgx2_drawable::{
    ColorRgba8, DrawableContent, DrawableFill, DrawableGraphicStyle, DrawableNode, DrawableStroke,
    DrawableTransformSpec, DrawableWrapSpec, DropShadowSpec, GradientStop, ImageFillTechnique,
    ParametricPresetSpec, PointF32, PresetShapeKind, ReflectionSpec, VectorPathSource,
};
use pgx2_font::{FontFace, FontRegistry};
use pgx2_image::encode_png_rgba;
use pgx2_layout::{
    paginate_document, FpPt, InlineSegment, LayoutConfig, PagePrimitive, PositionedLine,
    RenderedTableCell, RenderedTableRow, SceneGraph, TableCellBorderEdge, TableCellVisualStyle,
};
use pgx2_model::{
    CellAlign, CommentScope, CommentSpan, PagesDocument, PagesTable, RgbaColor, TableRichMetadata,
    TextAlignment, TocLeaderKind, TocNumberPosition, TocResolvedEntry,
};
use pgx2_pdf::{
    export_scene_to_pdf17, export_scene_to_pdf17_with_comments, Pdf17Inspector, PdfExportConfig,
};
use pgx2_shaping::{OpenTypeFeatureSet, ParagraphDirection, ShapingWordCache, TextShaper};
use pgx2_wire::{ObjectId, RawMessage};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

fn bundled_font_bytes(name: &str) -> Vec<u8> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/fonts")
        .join(name);
    std::fs::read(&p).unwrap_or_else(|e| panic!("failed to read {}: {}", p.display(), e))
}

fn make_line(
    text: &str,
    y: f32,
    family: &str,
    bold: bool,
    italic: bool,
    font_size: f32,
) -> PositionedLine {
    let u16_len = text.encode_utf16().count() as u32;
    PositionedLine {
        text: text.to_string(),
        utf16_start: 0,
        utf16_end: u16_len,
        x: FpPt::from_f32(60.0),
        y: FpPt::from_f32(y),
        baseline_y: FpPt::from_f32(y + font_size),
        width: FpPt::from_f32(220.0),
        target_width: FpPt::from_f32(460.0),
        height: FpPt::from_f32(font_size * 1.35),
        font_size: FpPt::from_f32(font_size),
        alignment: TextAlignment::Left,
        bold,
        italic,
        underline: false,
        color_hex: "#111827".to_string(),
        font_family: family.to_string(),
        tracked_change_bar_hex: None,
        list_marker: None,
        segments: Vec::new(),
        shaped: None,
    }
}

fn blank_scene() -> SceneGraph {
    let mut doc = PagesDocument::new_blank_korean_a4("seed").unwrap();
    let mut scene = paginate_document(&mut doc, &LayoutConfig::with_system_fonts()).unwrap();
    scene.pages[0].lines.clear();
    scene.pages[0].primitives.clear();
    scene
}

fn build_multi_family_registry(budget: &SecurityBudget) -> FontRegistry {
    let mut reg = FontRegistry::new();
    for (fname, alias) in [
        ("Carlito-Regular.ttf", "Carlito"),
        ("Carlito-Bold.ttf", "Carlito-Bold"),
        ("Carlito-Italic.ttf", "Carlito-Italic"),
        ("Carlito-BoldItalic.ttf", "Carlito-BoldItalic"),
    ] {
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/fonts")
            .join(fname);
        if p.exists() {
            let bytes = std::fs::read(&p).expect("read font");
            if let Ok(face) = FontFace::from_bytes(&bytes, 0, budget) {
                let id = reg.register_face(face);
                reg.add_alias(alias, id);
            }
        }
    }
    let sys = FontRegistry::shared_system_defaults();
    for i in 0..sys.face_count() {
        if let Some(f) = sys.face(i) {
            reg.register_face(f.clone());
        }
    }
    reg
}

fn build_dashed_red_border_edge() -> TableCellBorderEdge {
    let mut color_msg = RawMessage::default();
    color_msg.set_varint(1, 1);
    color_msg.set_f32(3, 220.0 / 255.0);
    color_msg.set_f32(4, 38.0 / 255.0);
    color_msg.set_f32(5, 38.0 / 255.0);
    color_msg.set_f32(6, 1.0);

    let mut pat_msg = RawMessage::default();
    pat_msg.set_varint(1, 2);
    pat_msg.set_f32(4, 4.0);
    pat_msg.set_f32(4, 2.0);

    let mut stroke_msg = RawMessage::default();
    stroke_msg.set_bytes(1, color_msg.encode());
    stroke_msg.set_f32(2, 1.5);
    stroke_msg.set_bytes(6, pat_msg.encode());

    let stroke = pgx2_model::decode_tsd_stroke_archive(&stroke_msg.encode())
        .expect("decode dashed TSD.StrokeArchive");
    TableCellBorderEdge::from_stroke(stroke)
}

#[test]
fn per_family_truetype_cid_embedding_covers_ascii_and_unicode_with_tounicode_and_tj_kerning() {
    let budget = SecurityBudget::strict_default();
    let mut scene = blank_scene();
    let reg = build_multi_family_registry(&budget);
    let carlito_bytes = bundled_font_bytes("Carlito-Regular.ttf");
    let carlito_face = FontFace::from_bytes(&carlito_bytes, 0, &budget).unwrap();
    let mut word_cache = ShapingWordCache::new();
    let feats = OpenTypeFeatureSet::standard_horizontal();
    let shaped_avatar = TextShaper::shape_line_single_face(
        "AVATAR Wave Typeface",
        0,
        &carlito_face,
        Q26Pt::from_int_pt(18),
        &feats,
        ParagraphDirection::LeftToRight,
        &mut word_cache,
    );

    scene.pages[0].font_registry = Some(reg);
    scene.pages[0].shaping_face = Some(carlito_face);

    let mut shaped_line = make_line("AVATAR Wave Typeface", 80.0, "Carlito", false, false, 18.0);
    shaped_line.shaped = Some(shaped_avatar);
    scene.pages[0].lines.push(shaped_line);
    scene.pages[0].lines.push(make_line(
        "Georgia Serif Sample",
        110.0,
        "Georgia",
        false,
        false,
        12.0,
    ));
    scene.pages[0].lines.push(make_line(
        "Georgia Bold Italic",
        130.0,
        "Georgia",
        true,
        true,
        12.0,
    ));
    scene.pages[0].lines.push(make_line(
        "Menlo Monospace Code",
        150.0,
        "Menlo",
        false,
        false,
        11.0,
    ));
    scene.pages[0].lines.push(make_line(
        "한글 ASCII Mixed 2026",
        170.0,
        "HelveticaNeue",
        false,
        false,
        12.0,
    ));

    let cfg = PdfExportConfig {
        compress_streams: false,
        ..PdfExportConfig::default()
    };
    let (pdf1, stats1) = export_scene_to_pdf17(&scene, &[], &cfg, &budget).unwrap();
    let (pdf2, _) = export_scene_to_pdf17(&scene, &[], &cfg, &budget).unwrap();
    assert_eq!(pdf1, pdf2, "per-family TTF PDF must be byte-reproducible");

    let report = Pdf17Inspector::inspect(&pdf1, &budget).unwrap();
    assert!(report.has_tounicode_cmap);
    assert_eq!(report.page_count, 1);
    assert!((report.media_boxes[0][2] - 595.28).abs() <= 2.0);
    assert!(report
        .extracted_unicode_text
        .contains("AVATAR Wave Typeface"));
    assert!(report
        .extracted_unicode_text
        .contains("Georgia Serif Sample"));
    assert!(report
        .extracted_unicode_text
        .contains("Georgia Bold Italic"));
    assert!(report
        .extracted_unicode_text
        .contains("Menlo Monospace Code"));
    assert!(report
        .extracted_unicode_text
        .contains("한글 ASCII Mixed 2026"));

    let raw = String::from_utf8_lossy(&pdf1);
    let cid_font_count = raw.matches("/Subtype /CIDFontType2").count();
    assert!(
        cid_font_count >= 2,
        "expected multiple per-family/style CIDFontType2 fonts, got {}",
        cid_font_count
    );
    assert!(
        !raw.contains("/F1 18.00 Tf") && !raw.contains("/F1 12.00 Tf"),
        "ASCII runs must use embedded CIDFontType2 instead of Base14 Helvetica /F1"
    );
    assert!(
        raw.contains("] TJ\n"),
        "expected shaped/kerned TJ array emission for AVATAR kerning"
    );
    assert!(stats1.unique_unicode_cids >= 25);
}

#[test]
fn table_rendering_consumes_table_cell_visual_style_merges_borders_and_wrapping() {
    let budget = SecurityBudget::strict_default();
    let mut scene = blank_scene();

    let dummy_tbl = PagesTable {
        attachment_id: ObjectId(1),
        table_info_id: ObjectId(2),
        table_model_id: ObjectId(3),
        tile_id: ObjectId(4),
        string_table_id: ObjectId(5),
        anchor_utf16: 0,
        name: "Styled".to_string(),
        rows: 2,
        cols: 2,
        header_rows: 1,
        repeat_header_rows: false,
        col_widths_pt: vec![120.0, 120.0],
        default_row_height_pt: 24.0,
        cells: BTreeMap::new(),
        ext: TableRichMetadata::default(),
    };

    let dashed_edge = build_dashed_red_border_edge();
    let mut hdr_vis = TableCellVisualStyle::from_resolved(dummy_tbl.resolved_cell_visual(0, 0));
    hdr_vis.bg_fill_rgba = Some(0xD8E2_ECFF);
    hdr_vis.fg_rgba = Some(0x1421_3DFF);
    hdr_vis.font_family = "Carlito".to_string();
    hdr_vis.font_size = FpPt::from_f32(13.0);
    hdr_vis.bold = true;
    hdr_vis.italic = true;
    hdr_vis.align = CellAlign::Center;
    hdr_vis.col_span = 2;
    hdr_vis.row_span = 1;
    hdr_vis.is_header_row = true;
    hdr_vis.borders = [Some(dashed_edge), None, None, None];

    let mut body_vis_left =
        TableCellVisualStyle::from_resolved(dummy_tbl.resolved_cell_visual(1, 0));
    body_vis_left.bg_fill_rgba = Some(0xF0FD_F4FF);
    body_vis_left.fg_rgba = Some(0x064E_3BFF);
    body_vis_left.font_family = "Carlito".to_string();
    body_vis_left.font_size = FpPt::from_f32(9.5);
    body_vis_left.bold = false;
    body_vis_left.italic = false;
    body_vis_left.is_header_row = false;

    let mut body_vis_right = body_vis_left.clone();
    body_vis_right.bg_fill_rgba = Some(0xFEF3_C7FF);
    body_vis_right.borders = [Some(dashed_edge), None, None, None];

    let row0 = RenderedTableRow {
        height: FpPt::from_f32(28.0),
        cells: vec![
            RenderedTableCell {
                display: "Merged Banner Header".to_string(),
                align: CellAlign::Center,
                bold: true,
                shaded: true,
                is_header: true,
                legacy_style: false,
            },
            RenderedTableCell {
                display: "COVERED_SHOULD_NOT_DRAW".to_string(),
                align: CellAlign::Auto,
                bold: false,
                shaded: false,
                is_header: true,
                legacy_style: false,
            },
        ],
        cell_visuals: vec![hdr_vis, body_vis_left.clone()],
    };
    let row1 = RenderedTableRow {
        height: FpPt::from_f32(44.0),
        cells: vec![
            RenderedTableCell {
                display: "Long wrapped multi-line table cell content that exceeds column width"
                    .to_string(),
                align: CellAlign::Auto,
                bold: false,
                shaded: false,
                is_header: false,
                legacy_style: false,
            },
            RenderedTableCell {
                display: "9,876.50".to_string(),
                align: CellAlign::Right,
                bold: false,
                shaded: false,
                is_header: false,
                legacy_style: false,
            },
        ],
        cell_visuals: vec![body_vis_left, body_vis_right],
    };

    scene.pages[0].primitives.push(PagePrimitive::TableSlice {
        x: FpPt::from_f32(50.0),
        y: FpPt::from_f32(90.0),
        col_widths: vec![FpPt::from_f32(120.0), FpPt::from_f32(120.0)],
        rows: vec![row0, row1],
    });

    let cfg = PdfExportConfig {
        compress_streams: false,
        ..PdfExportConfig::default()
    };
    let (pdf, _) = export_scene_to_pdf17(&scene, &[], &cfg, &budget).unwrap();
    let rep = Pdf17Inspector::inspect(&pdf, &budget).unwrap();
    assert!(rep.extracted_unicode_text.contains("Merged Banner Header"));
    assert!(
        !rep.extracted_unicode_text
            .contains("COVERED_SHOULD_NOT_DRAW"),
        "covered merged cell text must not be emitted"
    );
    assert!(rep.extracted_unicode_text.contains("9,876.50"));

    let raw = String::from_utf8_lossy(&pdf);
    assert!(
        !raw.contains("0.118 0.227 0.373 rg"),
        "hardcoded navy rgb(30,58,95) header must be eliminated"
    );
    assert!(
        raw.contains("0.847 0.886 0.925 rg"),
        "expected TableCellVisualStyle header bg #D8E2EC"
    );
    assert!(
        raw.contains("0.996 0.953 0.780 rg"),
        "expected TableCellVisualStyle cell bg #FEF3C7"
    );
    assert!(
        raw.contains("13.00 Tf"),
        "expected custom 13pt table header font size from TableCellVisualStyle"
    );
    assert!(
        raw.contains("9.50 Tf"),
        "expected custom 9.5pt table body font size from TableCellVisualStyle"
    );
    assert!(
        raw.contains("W n\n"),
        "expected cell clipping rect around table text"
    );
    assert!(
        raw.contains("] 0 d\n"),
        "expected dashed border pattern from TableCellBorderEdge"
    );
}

#[test]
fn multistop_type3_gradients_shadows_reflections_and_image_fill_render_deterministically() {
    let budget = SecurityBudget::strict_default();
    let mut scene = blank_scene();

    let rgba = vec![
        255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255,
    ];
    let png = encode_png_rgba(2, 2, &rgba, None).unwrap();
    let mut assets = BTreeMap::new();
    assets.insert("tile_swatch.png".to_string(), png);
    scene.pages[0].raw_media_assets = Arc::new(assets);

    let linear_3stop = DrawableNode {
        id: ObjectId(5001),
        page_index: 0,
        z_order: 1,
        locked: false,
        transform: DrawableTransformSpec::from_xywh(60.0, 80.0, 180.0, 80.0),
        wrap: DrawableWrapSpec::none_overlay(),
        style: DrawableGraphicStyle {
            fill: DrawableFill::LinearGradient {
                angle_deg: 45.0,
                stops: vec![
                    GradientStop::new(0.0, ColorRgba8::rgb(239, 68, 68)),
                    GradientStop::new(0.45, ColorRgba8::rgb(250, 204, 21)),
                    GradientStop::new(1.0, ColorRgba8::rgb(37, 99, 235)),
                ],
                opacity: 0.9,
            },
            stroke: Some(DrawableStroke::solid(ColorRgba8::SLATE_900, 1.0)),
            opacity: 1.0,
            shadow: Some(DropShadowSpec {
                color: ColorRgba8::rgba(15, 23, 42, 180),
                angle_deg: 315.0,
                offset_pt: 4.0,
                blur_radius_pt: 5.0,
                opacity: 0.35,
            }),
            reflection: Some(ReflectionSpec {
                opacity: 0.32,
                fade_height_ratio: 0.45,
                gap_pt: 3.0,
            }),
            ..DrawableGraphicStyle::default()
        },
        accessibility_description: String::new(),
        content: DrawableContent::VectorShape {
            path_source: VectorPathSource::Preset(ParametricPresetSpec::with_corner_radius(8.0)),
            text_caption: "3-Stop Linear".to_string(),
        },
    };

    let radial_4stop = DrawableNode {
        id: ObjectId(5002),
        page_index: 0,
        z_order: 2,
        locked: false,
        transform: DrawableTransformSpec::from_xywh(280.0, 80.0, 140.0, 100.0),
        wrap: DrawableWrapSpec::none_overlay(),
        style: DrawableGraphicStyle {
            fill: DrawableFill::RadialGradient {
                center_norm: PointF32::new(0.5, 0.5),
                focal_norm: PointF32::new(0.35, 0.35),
                radius_scale: 0.7,
                stops: vec![
                    GradientStop::new(0.0, ColorRgba8::WHITE),
                    GradientStop::new(0.3, ColorRgba8::rgb(125, 211, 252)),
                    GradientStop::new(0.7, ColorRgba8::rgb(59, 130, 246)),
                    GradientStop::new(1.0, ColorRgba8::rgb(30, 58, 138)),
                ],
                opacity: 1.0,
            },
            stroke: None,
            opacity: 1.0,
            shadow: None,
            reflection: None,
            ..DrawableGraphicStyle::default()
        },
        accessibility_description: String::new(),
        content: DrawableContent::VectorShape {
            path_source: VectorPathSource::Preset(ParametricPresetSpec {
                kind: PresetShapeKind::Ellipse,
                ..ParametricPresetSpec::default()
            }),
            text_caption: String::new(),
        },
    };

    let image_fill_shape = DrawableNode {
        id: ObjectId(5003),
        page_index: 0,
        z_order: 3,
        locked: false,
        transform: DrawableTransformSpec::from_xywh(60.0, 260.0, 120.0, 80.0),
        wrap: DrawableWrapSpec::none_overlay(),
        style: DrawableGraphicStyle {
            fill: DrawableFill::ImageFill {
                asset_name: "tile_swatch.png".to_string(),
                technique: ImageFillTechnique::ScaleToFit,
                tint: Some(ColorRgba8::rgba(37, 99, 235, 96)),
                scale: 1.0,
            },
            stroke: None,
            opacity: 1.0,
            shadow: None,
            reflection: None,
            ..DrawableGraphicStyle::default()
        },
        accessibility_description: String::new(),
        content: DrawableContent::VectorShape {
            path_source: VectorPathSource::Preset(ParametricPresetSpec {
                kind: PresetShapeKind::Rectangle,
                ..ParametricPresetSpec::default()
            }),
            text_caption: String::new(),
        },
    };

    scene.pages[0].drawable_scene.nodes = vec![linear_3stop, radial_4stop, image_fill_shape];

    let cfg = PdfExportConfig {
        compress_streams: false,
        ..PdfExportConfig::default()
    };
    let (pdf1, _) = export_scene_to_pdf17(&scene, &[], &cfg, &budget).unwrap();
    let (pdf2, _) = export_scene_to_pdf17(&scene, &[], &cfg, &budget).unwrap();
    assert_eq!(
        pdf1, pdf2,
        "gradient/shadow/reflection PDF must be deterministic"
    );

    let rep = Pdf17Inspector::inspect(&pdf1, &budget).unwrap();
    assert_eq!(rep.page_count, 1);
    assert_eq!(rep.verified_object_offsets, rep.xref_entry_count - 1);

    let raw = String::from_utf8_lossy(&pdf1);
    assert_eq!(
        raw.matches("/FunctionType 3").count(),
        2,
        "expected Type 3 stitching functions for both 3-stop linear and 4-stop radial gradients"
    );
    assert!(raw.contains("/Bounds [0.45]"));
    assert!(raw.contains("/Bounds [0.3 0.7]"));
    assert!(raw.contains("/ShadingType 2"));
    assert!(raw.contains("/ShadingType 3"));
    assert!(
        raw.contains("1.0000 0.0000 0.0000 -1.0000 0.000"),
        "expected vertically flipped CTM for shape reflection"
    );
    assert!(
        raw.contains("/Type /ExtGState"),
        "expected ExtGState alpha dictionaries for shadow/reflection/tint"
    );
}

#[test]
fn floating_shape_box_emits_bezier_paths_tail_arrows_1d_lines_and_measured_highlight_widths() {
    let budget = SecurityBudget::strict_default();
    let mut scene = blank_scene();

    scene.pages[0]
        .primitives
        .push(PagePrimitive::FloatingShapeBox {
            shape_id: ObjectId(6001),
            x: FpPt::from_f32(70.0),
            y: FpPt::from_f32(100.0),
            width: FpPt::from_f32(140.0),
            height: FpPt::from_f32(40.0),
            corner_radius: FpPt::from_f32(0.0),
            fill_hex: None,
            stroke_hex: Some("#1d4ed8".to_string()),
            stroke_width: FpPt::from_f32(2.0),
            has_shadow: false,
            bezier_path: Some("M 0 20 c 35 -20 95 20 140 0".to_string()),
            tail_arrow: true,
            lines: Vec::new(),
        });

    scene.pages[0]
        .primitives
        .push(PagePrimitive::FloatingShapeBox {
            shape_id: ObjectId(6002),
            x: FpPt::from_f32(70.0),
            y: FpPt::from_f32(180.0),
            width: FpPt::from_f32(200.0),
            height: FpPt::from_f32(1.0),
            corner_radius: FpPt::from_f32(0.0),
            fill_hex: None,
            stroke_hex: Some("#334155".to_string()),
            stroke_width: FpPt::from_f32(1.2),
            has_shadow: false,
            bezier_path: None,
            tail_arrow: false,
            lines: Vec::new(),
        });

    let mut narrow_hl = make_line("iiiiii", 240.0, "Carlito", false, false, 14.0);
    narrow_hl.segments.push(InlineSegment {
        text: "iiiiii".to_string(),
        bold: false,
        italic: false,
        underline: false,
        strikethrough: false,
        superscript: false,
        subscript: false,
        monospace: false,
        font_family: Some("Carlito".to_string()),
        font_size_override: None,
        color_hex: "#000000".to_string(),
        background_hex: Some("#fef08a".to_string()),
    });
    let mut wide_hl = make_line("WWWWWW", 270.0, "Carlito", false, false, 14.0);
    wide_hl.segments.push(InlineSegment {
        text: "WWWWWW".to_string(),
        bold: false,
        italic: false,
        underline: false,
        strikethrough: false,
        superscript: false,
        subscript: false,
        monospace: false,
        font_family: Some("Carlito".to_string()),
        font_size_override: None,
        color_hex: "#000000".to_string(),
        background_hex: Some("#fef08a".to_string()),
    });
    scene.pages[0].lines.push(narrow_hl);
    scene.pages[0].lines.push(wide_hl);

    let cfg = PdfExportConfig {
        compress_streams: false,
        ..PdfExportConfig::default()
    };
    let (pdf, _) = export_scene_to_pdf17(&scene, &[], &cfg, &budget).unwrap();
    let rep = Pdf17Inspector::inspect(&pdf, &budget).unwrap();
    assert_eq!(rep.page_count, 1);

    let raw = String::from_utf8_lossy(&pdf);
    assert!(
        raw.contains(" c\n"),
        "expected cubic bezier operator from FloatingShapeBox bezier_path"
    );
    assert!(
        raw.contains("h\nf\n"),
        "expected closed filled arrowhead triangle for tail_arrow"
    );
    assert!(
        raw.contains("70.000") && raw.contains("270.000"),
        "expected 1D horizontal line spanning x=70..270"
    );

    let hl_widths: Vec<f32> = raw
        .lines()
        .filter(|l| l.ends_with(" re") && l.starts_with("58.500 "))
        .filter_map(|l| l.split_whitespace().nth(2)?.parse::<f32>().ok())
        .collect();
    assert_eq!(
        hl_widths.len(),
        2,
        "expected 2 highlight rects: {hl_widths:?}"
    );
    assert!(
        hl_widths[1] > hl_widths[0] * 2.0,
        "expected measured highlight width for WWWWWW ({}) > 2x iiiiii ({})",
        hl_widths[1],
        hl_widths[0]
    );
}

#[test]
fn hierarchical_outlines_and_comment_text_annotations_are_nested_and_deterministic() {
    let budget = SecurityBudget::strict_default();
    let mut doc = PagesDocument::new_blank_korean_a4(
        "Chapter 1 Introduction\nDetailed paragraph for review.",
    )
    .unwrap();
    let mut scene = paginate_document(&mut doc, &LayoutConfig::with_system_fonts()).unwrap();

    let mk_toc = |idx: usize, lvl: u8, title: &str| TocResolvedEntry {
        toc_id: ObjectId(7000),
        entry_index: idx,
        heading_level: lvl,
        display_title: title.to_string(),
        anchor_id: format!("h-{}", idx),
        target_page_index: 0,
        formatted_page_label: "1".to_string(),
        indent_pt: ((lvl - 1) as f32) * 14.0,
        font_size_pt: 11.0,
        bold: lvl == 1,
        italic: false,
        color: RgbaColor {
            r: 15,
            g: 23,
            b: 42,
            a: 255,
        },
        leader: TocLeaderKind::Dots,
        number_position: TocNumberPosition::RightAlignedWithLeader,
        space_before_pt: 2.0,
        space_after_pt: 2.0,
    };
    scene.toc_entries = vec![
        mk_toc(0, 1, "Chapter 1"),
        mk_toc(1, 2, "Section 1.1"),
        mk_toc(2, 3, "Subsection 1.1.1"),
        mk_toc(3, 2, "Section 1.2"),
        mk_toc(4, 1, "Chapter 2"),
    ];

    let comments = vec![
        CommentSpan {
            highlight_id: ObjectId(8001),
            comment_id: ObjectId(8002),
            scope: CommentScope::Body,
            utf16_start: 0,
            utf16_end: 9,
            quoted_text: "Chapter 1".to_string(),
            comment_text: "Verify chapter numbering and intro tone.".to_string(),
            author_name: Some("QA Reviewer".to_string()),
        },
        CommentSpan {
            highlight_id: ObjectId(8003),
            comment_id: ObjectId(8004),
            scope: CommentScope::Footnote { footnote_number: 1 },
            utf16_start: 0,
            utf16_end: 5,
            quoted_text: String::new(),
            comment_text: "Footnote citation check.".to_string(),
            author_name: None,
        },
    ];

    let cfg = PdfExportConfig {
        compress_streams: false,
        ..PdfExportConfig::default()
    };
    let (pdf1, stats1) =
        export_scene_to_pdf17_with_comments(&scene, &[], &comments, &cfg, None, &budget).unwrap();
    let (pdf2, stats2) =
        export_scene_to_pdf17_with_comments(&scene, &[], &comments, &cfg, None, &budget).unwrap();

    assert_eq!(
        pdf1, pdf2,
        "outlines + comments PDF must be byte-reproducible"
    );
    assert_eq!(stats1.outline_bookmarks, 5);
    assert_eq!(
        stats1.link_annotations, 0,
        "Text annotations must not inflate link_annotations"
    );
    assert_eq!(stats1, stats2);

    let rep = Pdf17Inspector::inspect(&pdf1, &budget).unwrap();
    assert_eq!(rep.outline_item_count, 5);
    assert_eq!(rep.link_annotation_count, 0);
    assert_eq!(rep.verified_object_offsets, rep.xref_entry_count - 1);

    let raw = String::from_utf8_lossy(&pdf1);
    assert_eq!(
        raw.matches("/Subtype /Text").count(),
        2,
        "expected 2 /Annot /Subtype /Text comment annotations"
    );
    assert!(raw.contains("/Name /Comment"));
    assert!(raw.contains("/NM (pgx2-comment-8002-0)"));
    assert!(raw.contains("/NM (pgx2-comment-8004-0)"));

    let parent_counts_with_children = raw.matches("/First ").count();
    assert!(
        parent_counts_with_children >= 3,
        "expected hierarchical /First links on Outlines root, Chapter 1, and Section 1.1; got {}",
        parent_counts_with_children
    );
    assert!(
        raw.contains("/Count 3 >>"),
        "Chapter 1 must report 3 nested open descendants (1.1, 1.1.1, 1.2)"
    );
    assert!(
        raw.contains("/Count 1 >>"),
        "Section 1.1 must report 1 nested open descendant (1.1.1)"
    );
    assert!(
        raw.contains("/Count 5 >>"),
        "Outlines root must report total 5 open descendants"
    );
}
