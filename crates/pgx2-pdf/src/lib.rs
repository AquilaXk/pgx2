#![forbid(unsafe_code)]

//! Pure-Rust PDF 1.7 document writer, ToUnicode CMap/CID font embedding, and xref inspector.

mod content_stream;
mod font_cmap;
mod objects;
mod shape_effects;
mod table_render;
mod writer;

#[doc(hidden)]
pub use content_stream::{estimate_pdf_text_width_pt, PdfContentStream};
#[doc(hidden)]
pub use font_cmap::{
    ascii_char_width_1000, unicode_char_width_1000, Base14FontSlot, PdfEncodedSpan, PdfFontTable,
    CID_BOLD_RESOURCE, CID_REGULAR_RESOURCE, SYNTHETIC_BOLD_STROKE_EM,
};
#[doc(hidden)]
pub use objects::Pdf17Inspector;
pub use objects::{Pdf17InspectionReport, PdfError};
#[doc(hidden)]
pub use objects::{PdfDocumentBuilder, PdfObjId, PdfObjectBody, PdfValue};
#[doc(hidden)]
pub use writer::export_scene_to_pdf17;
#[doc(hidden)]
pub use writer::export_scene_to_pdf17_with_comments;
pub use writer::{PdfExportConfig, PdfExportStats};

#[cfg(test)]
mod tests {
    use super::*;
    use pgx2_contracts::SecurityBudget;
    use pgx2_layout::{paginate_document, LayoutConfig};
    use pgx2_model::{HyperlinkSpan, PagesDocument};
    use pgx2_wire::ObjectId;

    #[test]
    fn exports_searchable_korean_and_english_pdf17_and_passes_xref_inspector() {
        let body =
            "러스트 PDF 1.7 네이티브 내보내기 검증\nIWA Vector Engine 2026 수식 ± √ ∑ 테스트";
        let mut doc = PagesDocument::new_blank_korean_a4(body).unwrap();
        let scene = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();
        let links = vec![HyperlinkSpan {
            attachment_id: ObjectId(901),
            utf16_start: 25,
            utf16_end: 36,
            url: "https://example.org/pgx2".to_string(),
        }];

        let budget = SecurityBudget::strict_default();
        let cfg = PdfExportConfig {
            title: "순수 Rust 테스트 문서".to_string(),
            ..PdfExportConfig::default()
        };
        let (pdf_bytes, stats) = export_scene_to_pdf17(&scene, &links, &cfg, &budget).unwrap();
        assert_eq!(stats.page_count, 1);
        assert!(stats.unique_unicode_cids >= 10);
        assert_eq!(stats.link_annotations, 1);

        let report = Pdf17Inspector::inspect(&pdf_bytes, &budget).unwrap();
        assert_eq!(report.version_header, "%PDF-1.7");
        assert!(report.has_binary_marker);
        assert_eq!(report.page_count, 1);
        assert_eq!(report.verified_object_offsets, report.xref_entry_count - 1);
        assert_eq!(report.link_annotation_count, 1);
        assert!(report.has_tounicode_cmap);
        assert!(report.extracted_unicode_text.contains("러스트"));
        assert!(report.extracted_unicode_text.contains("내보내기"));
        assert!(report.extracted_unicode_text.contains("IWA Vector Engine"));
    }

    #[test]
    fn enforces_pdf_object_budget_pgx2_b023_and_deduplicates_streams() {
        let mut tiny_budget = SecurityBudget::strict_default();
        tiny_budget = tiny_budget.with_max_pdf_objects(3);
        let mut doc = PagesDocument::new_blank_korean_a4("예산 초과 검증").unwrap();
        let scene = paginate_document(&mut doc, &LayoutConfig::default()).unwrap();
        let err = export_scene_to_pdf17(&scene, &[], &PdfExportConfig::default(), &tiny_budget)
            .unwrap_err();
        assert!(matches!(err, PdfError::Budget(b) if b.code() == "PGX2-B023"));

        let normal_budget = SecurityBudget::strict_default();
        let mut builder = PdfDocumentBuilder::new(true);
        let payload = vec![0x42u8; 256];
        let id1 = builder
            .add_deduped_stream(0x1111, Vec::new(), payload.clone(), false, &normal_budget)
            .unwrap();
        let id2 = builder
            .add_deduped_stream(0x1111, Vec::new(), payload, false, &normal_budget)
            .unwrap();
        assert_eq!(id1, id2);
        assert_eq!(builder.dedup_hits, 1);
    }

    #[test]
    fn adaptive_cff_cubic_to_quad_subdivision_meets_half_unit_tolerance_and_respects_budget() {
        let p0 = (0.0f32, 0.0f32);
        let c1 = (120.0f32, 680.0f32);
        let c2 = (580.0f32, -420.0f32);
        let p3 = (700.0f32, 300.0f32);

        let mut pts = Vec::new();
        font_cmap::subdivide_cubic_to_quad_points(p0, c1, c2, p3, 0.5, 6, 4096, &mut pts);
        assert!(
            pts.len() >= 8 && pts.len().is_multiple_of(2),
            "high-curvature S-curve must adaptively subdivide into >=4 quadratics, got {} pts",
            pts.len()
        );

        let eval_cubic = |t: f32| -> (f32, f32) {
            let u = 1.0 - t;
            let x = u * u * u * p0.0
                + 3.0 * u * u * t * c1.0
                + 3.0 * u * t * t * c2.0
                + t * t * t * p3.0;
            let y = u * u * u * p0.1
                + 3.0 * u * u * t * c1.1
                + 3.0 * u * t * t * c2.1
                + t * t * t * p3.1;
            (x, y)
        };
        let eval_quad = |a: (f32, f32), b: (f32, f32), c: (f32, f32), t: f32| -> (f32, f32) {
            let u = 1.0 - t;
            (
                u * u * a.0 + 2.0 * u * t * b.0 + t * t * c.0,
                u * u * a.1 + 2.0 * u * t * b.1 + t * t * c.1,
            )
        };

        type QuadSegF32 = ((f32, f32), (f32, f32), (f32, f32));
        let mut quad_segs: Vec<QuadSegF32> = Vec::new();
        let mut cur_start = p0;
        for pair in pts.as_chunks::<2>().0 {
            let ctrl = (pair[0].0 as f32, pair[0].1 as f32);
            let end = (pair[1].0 as f32, pair[1].1 as f32);
            assert!(!pair[0].2 && pair[1].2);
            quad_segs.push((cur_start, ctrl, end));
            cur_start = end;
        }

        let mut max_err = 0.0f32;
        for si in 0..=100 {
            let t = (si as f32) / 100.0;
            let cp = eval_cubic(t);
            let mut best = f32::INFINITY;
            for &(qa, qb, qc) in &quad_segs {
                for qi in 0..=200 {
                    let qt = (qi as f32) / 200.0;
                    let qp = eval_quad(qa, qb, qc, qt);
                    let d = (cp.0 - qp.0).hypot(cp.1 - qp.1);
                    if d < best {
                        best = d;
                    }
                }
            }
            max_err = max_err.max(best);
        }
        assert!(
            max_err <= 0.75,
            "adaptive subdivision max error (including i16 rounding) should stay <= 0.75 fu, got {}",
            max_err
        );

        let mut outline = pgx2_font::DesignGlyphOutline::default();
        outline.commands.push(pgx2_font::DesignOutlineCmd::MoveTo(
            pgx2_font::DesignPoint { x: 0, y: 0 },
        ));
        for _ in 0..20 {
            outline.commands.push(pgx2_font::DesignOutlineCmd::CubicTo(
                pgx2_font::DesignPoint { x: 120, y: 680 },
                pgx2_font::DesignPoint { x: 580, y: -420 },
                pgx2_font::DesignPoint { x: 700, y: 300 },
            ));
        }
        outline.commands.push(pgx2_font::DesignOutlineCmd::Close);
        let tight_budget = SecurityBudget::strict_default().with_max_raster_path_segments(64);
        let contours =
            font_cmap::convert_design_outline_to_tt_contours(&outline, 1.0, &tight_budget);
        let total_pts: usize = contours.iter().map(Vec::len).sum();
        assert!(
            total_pts <= 128,
            "SecurityBudget max_raster_path_segments must cap glyph contour points, got {}",
            total_pts
        );
    }

    #[test]
    fn gradient_inflection_blur_zero_padding_and_floating_shape_style_unification() {
        assert!((shape_effects::gradient_inflection_exponent(0.5) - 1.0).abs() < 1.0e-5);
        assert!((shape_effects::gradient_inflection_exponent(0.25) - 0.5).abs() < 1.0e-4);
        assert!(
            (shape_effects::gradient_inflection_exponent(0.75) - (0.5f32.ln() / 0.75f32.ln()))
                .abs()
                < 1.0e-4
        );

        let mut mask = vec![255u8; 9 * 9];
        shape_effects::blur_mask_3pass_zero_padded(&mut mask, 9, 9, 2);
        assert!(
            mask[0] < mask[4 * 9 + 4],
            "zero-padded 3-pass blur must decay corners ({}) below center ({})",
            mask[0],
            mask[4 * 9 + 4]
        );

        let gs = shape_effects::floating_shape_to_graphic_style(
            Some(pgx2_drawable::ColorRgba8::rgb(219, 234, 254)),
            Some(pgx2_drawable::ColorRgba8::rgb(29, 78, 216)),
            2.0,
            true,
            true,
        );
        assert!(matches!(gs.fill, pgx2_drawable::DrawableFill::Solid(_)));
        assert!(gs.shadow.is_some());
        assert_eq!(
            gs.stroke.as_ref().map(|s| s.start_arrow),
            Some(pgx2_drawable::ArrowheadKind::FilledTriangle)
        );
    }

    #[test]
    fn table_title_error_badge_and_all_cell_control_widgets_emit_valid_pdf_ops() {
        let budget = SecurityBudget::strict_default();
        let mut doc = PdfDocumentBuilder::new(false);
        let mut cs = PdfContentStream::new(792.0);
        let mut res = writer::PageResourceCollector::new();
        let mut fonts = PdfFontTable::new();

        table_render::emit_pdf_table_title(
            &mut doc,
            &mut cs,
            &mut res,
            &mut fonts,
            50.0,
            60.0,
            300.0,
            20.0,
            "Quarterly Revenue Summary",
            "HelveticaNeue",
            12.0,
            0x0F17_2AFF,
            Some(0xF1F5_F9FF),
            &budget,
        )
        .unwrap();

        table_render::emit_pdf_formula_error_badge(&mut cs, &mut fonts, 50.0, 90.0, 80.0, 22.0);

        let widgets = [
            table_render::PdfCellControlWidget::Checkbox { checked: true },
            table_render::PdfCellControlWidget::Checkbox { checked: false },
            table_render::PdfCellControlWidget::StarRating {
                filled: 4,
                max_stars: 5,
            },
            table_render::PdfCellControlWidget::Slider { fraction: 0.65 },
            table_render::PdfCellControlWidget::Stepper {
                label: "42".to_string(),
            },
            table_render::PdfCellControlWidget::PopUpMenu {
                label: "Active".to_string(),
            },
        ];
        for (i, w) in widgets.iter().enumerate() {
            table_render::emit_pdf_cell_control_widget(
                &mut cs,
                &mut fonts,
                w,
                50.0 + (i as f32) * 80.0,
                120.0,
                76.0,
                22.0,
                [4.0, 3.0, 4.0, 3.0],
                pgx2_drawable::ColorRgba8::SLATE_900,
            );
        }

        let stream = String::from_utf8(cs.into_bytes()).unwrap();
        assert!(stream.contains("Quarterly Revenue Summary"));
        assert!(stream.contains("(!) Tj"));
        assert!(stream.contains("(42) Tj"));
        assert!(stream.contains("(Active) Tj"));
        assert!(stream.contains("0.863 0.149 0.149 rg"));
        assert!(stream.contains("0.961 0.620 0.043 rg"));
    }

    #[test]
    fn colr_cpal_vector_emoji_and_underline_strikeout_metrics_emit_cleanly() {
        let budget = SecurityBudget::strict_default();
        let mut head = vec![0u8; 54];
        head[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        head[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes());
        head[18..20].copy_from_slice(&1000u16.to_be_bytes());
        head[50..52].copy_from_slice(&1i16.to_be_bytes());

        let mut hhea = vec![0u8; 36];
        hhea[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        hhea[4..6].copy_from_slice(&800i16.to_be_bytes());
        hhea[6..8].copy_from_slice(&(-200i16).to_be_bytes());
        hhea[34..36].copy_from_slice(&4u16.to_be_bytes());

        let mut maxp = vec![0u8; 32];
        maxp[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        maxp[4..6].copy_from_slice(&4u16.to_be_bytes());

        let mut post = vec![0u8; 32];
        post[0..4].copy_from_slice(&0x0003_0000u32.to_be_bytes());
        post[8..10].copy_from_slice(&(-140i16).to_be_bytes());
        post[10..12].copy_from_slice(&80i16.to_be_bytes());

        let mut os2 = vec![0u8; 78];
        os2[0..2].copy_from_slice(&1u16.to_be_bytes());
        os2[4..6].copy_from_slice(&400u16.to_be_bytes());
        os2[26..28].copy_from_slice(&70i16.to_be_bytes());
        os2[28..30].copy_from_slice(&320i16.to_be_bytes());
        os2[68..70].copy_from_slice(&800i16.to_be_bytes());
        os2[70..72].copy_from_slice(&(-200i16).to_be_bytes());

        let mut cmap = Vec::new();
        cmap.extend_from_slice(&0u16.to_be_bytes());
        cmap.extend_from_slice(&1u16.to_be_bytes());
        cmap.extend_from_slice(&3u16.to_be_bytes());
        cmap.extend_from_slice(&10u16.to_be_bytes());
        cmap.extend_from_slice(&12u32.to_be_bytes());
        cmap.extend_from_slice(&12u16.to_be_bytes());
        cmap.extend_from_slice(&0u16.to_be_bytes());
        cmap.extend_from_slice(&28u32.to_be_bytes());
        cmap.extend_from_slice(&0u32.to_be_bytes());
        cmap.extend_from_slice(&1u32.to_be_bytes());
        cmap.extend_from_slice(&0x1F600u32.to_be_bytes());
        cmap.extend_from_slice(&0x1F600u32.to_be_bytes());
        cmap.extend_from_slice(&1u32.to_be_bytes());

        let mk_rect_glyf = |x0: i16, y0: i16, x1: i16, y1: i16| -> Vec<u8> {
            let mut g = Vec::new();
            g.extend_from_slice(&1i16.to_be_bytes());
            g.extend_from_slice(&x0.to_be_bytes());
            g.extend_from_slice(&y0.to_be_bytes());
            g.extend_from_slice(&x1.to_be_bytes());
            g.extend_from_slice(&y1.to_be_bytes());
            g.extend_from_slice(&3u16.to_be_bytes());
            g.extend_from_slice(&0u16.to_be_bytes());
            g.extend_from_slice(&[0x01, 0x01, 0x01, 0x01]);
            let xs = [x0, x0, x1, x1];
            let ys = [y0, y1, y1, y0];
            let mut px = 0i16;
            for x in xs {
                g.extend_from_slice(&(x - px).to_be_bytes());
                px = x;
            }
            let mut py = 0i16;
            for y in ys {
                g.extend_from_slice(&(y - py).to_be_bytes());
                py = y;
            }
            while !g.len().is_multiple_of(4) {
                g.push(0);
            }
            g
        };

        let mut glyf = Vec::new();
        let mut loca = Vec::new();
        for g in [
            mk_rect_glyf(50, 0, 550, 700),
            mk_rect_glyf(50, 0, 950, 800),
            mk_rect_glyf(100, 100, 900, 750),
            mk_rect_glyf(300, 300, 700, 550),
        ] {
            loca.extend_from_slice(&(glyf.len() as u32).to_be_bytes());
            glyf.extend_from_slice(&g);
        }
        loca.extend_from_slice(&(glyf.len() as u32).to_be_bytes());

        let mut hmtx = Vec::new();
        for _ in 0..4 {
            hmtx.extend_from_slice(&1000u16.to_be_bytes());
            hmtx.extend_from_slice(&50i16.to_be_bytes());
        }

        let mut colr = Vec::new();
        colr.extend_from_slice(&0u16.to_be_bytes());
        colr.extend_from_slice(&1u16.to_be_bytes());
        colr.extend_from_slice(&14u32.to_be_bytes());
        colr.extend_from_slice(&20u32.to_be_bytes());
        colr.extend_from_slice(&2u16.to_be_bytes());
        colr.extend_from_slice(&1u16.to_be_bytes());
        colr.extend_from_slice(&0u16.to_be_bytes());
        colr.extend_from_slice(&2u16.to_be_bytes());
        colr.extend_from_slice(&2u16.to_be_bytes());
        colr.extend_from_slice(&0u16.to_be_bytes());
        colr.extend_from_slice(&3u16.to_be_bytes());
        colr.extend_from_slice(&1u16.to_be_bytes());

        let mut cpal = Vec::new();
        cpal.extend_from_slice(&0u16.to_be_bytes());
        cpal.extend_from_slice(&2u16.to_be_bytes());
        cpal.extend_from_slice(&1u16.to_be_bytes());
        cpal.extend_from_slice(&2u16.to_be_bytes());
        cpal.extend_from_slice(&14u32.to_be_bytes());
        cpal.extend_from_slice(&0u16.to_be_bytes());
        cpal.extend_from_slice(&[0x00, 0xCC, 0xFF, 0xFF]);
        cpal.extend_from_slice(&[0x22, 0x33, 0xEE, 0xFF]);

        let sfnt = pgx2_font::assemble_sfnt_binary(
            vec![
                (pgx2_font::SfntTag::HEAD, head),
                (pgx2_font::SfntTag::HHEA, hhea),
                (pgx2_font::SfntTag::MAXP, maxp),
                (pgx2_font::SfntTag::OS2, os2),
                (pgx2_font::SfntTag::POST, post),
                (pgx2_font::SfntTag::CMAP, cmap),
                (pgx2_font::SfntTag::LOCA, loca),
                (pgx2_font::SfntTag::GLYF, glyf),
                (pgx2_font::SfntTag::HMTX, hmtx),
                (pgx2_font::SfntTag::COLR, colr),
                (pgx2_font::SfntTag::CPAL, cpal),
            ],
            false,
        );

        let face = pgx2_font::FontFace::from_bytes(&sfnt, 0, &budget).unwrap();
        let fonts = PdfFontTable::with_font_bytes(&sfnt, &budget);
        let (ul_off, ul_thk) = fonts.resolve_underline_metrics_pt("", 20.0, false, false, false);
        assert!(
            (ul_off - 2.8).abs() < 0.05,
            "post underline_position=-140 -> 2.8pt, got {}",
            ul_off
        );
        assert!(
            (ul_thk - 1.6).abs() < 0.05,
            "post underline_thickness=80 -> 1.6pt, got {}",
            ul_thk
        );
        let (st_off, st_thk) = fonts.resolve_strikeout_metrics_pt("", 20.0, false, false, false);
        assert!(
            (st_off - 6.4).abs() < 0.05,
            "OS/2 strikeout_position=320 -> 6.4pt, got {}",
            st_off
        );
        assert!(
            (st_thk - 1.4).abs() < 0.05,
            "OS/2 strikeout_size=70 -> 1.4pt, got {}",
            st_thk
        );

        let mut doc = PdfDocumentBuilder::new(false);
        let mut cs = PdfContentStream::new(792.0);
        let mut res = writer::PageResourceCollector::new();
        let adv = writer::emit_pdf_colr_glyph(
            &mut doc,
            &mut cs,
            &mut res,
            &face,
            1,
            72.0,
            120.0,
            18.0,
            pgx2_drawable::ColorRgba8::BLACK,
            &budget,
        )
        .unwrap();
        assert_eq!(adv, Some(18.0));
        let raw = String::from_utf8(cs.into_bytes()).unwrap();
        assert!(
            raw.contains("1.000 0.800 0.000 rg"),
            "expected COLR layer 0 fill color"
        );
        assert!(
            raw.contains("0.933 0.200 0.133 rg"),
            "expected COLR layer 1 fill color"
        );
        assert_eq!(
            raw.matches("f\n").count(),
            2,
            "expected 2 filled COLR vector layers"
        );
    }
}
