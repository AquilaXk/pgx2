#![forbid(unsafe_code)]

//! Comprehensive fail-closed tests verifying `SecurityBudget::validate()` (`PGX2-B027`)
//! is enforced unconditionally across all untrusted-input entrypoints in every crate.

use pgx2::{build_sample_pages_bytes, Editor, QueryOptimizer};
use pgx2_calc::{
    parse_formula_ast, CalcTableSheet, CalcValue, CellCoord, CellResolver, CompiledFormula,
};
use pgx2_chart::{bind_and_render_chart_svg, solve_chart_layout, ChartKind, ChartSpec};
use pgx2_container::{
    classify_container_bytes_with_budget, extract_quicklook_thumbnail_with_budget,
    read_zip_entries_with_budget, PagesPackage,
};
use pgx2_contracts::{BudgetViolation, SecurityBudget};
use pgx2_crypto::{
    decrypt_zip_entries_all, decrypt_zip_entries_selective, encrypt_zip_entries_os_random,
    encrypt_zip_entries_seeded, Iwpv2Verifier,
};
use pgx2_drawable::{ColorRgba8, DrawableSceneLayer, DropShadowSpec, FillRule};
use pgx2_equation::{
    compile_latex_equation, compile_mathml_equation, parse_latex_equation, parse_mathml_equation,
};
use pgx2_ffi::{FfiHandleArena, Pgx2StatusCode};
use pgx2_font::{FontFace, FontRegistry, SfntDirectory, TtcDirectory};
use pgx2_image::{
    decode_bmp, decode_gif, decode_gif_animation, decode_image,
    decode_image_or_passthrough_placeholder, decode_image_with_diagnostics, decode_jpeg,
    decode_png, decode_tiff, inspect_heif_container, probe_image_header,
    raw_bytes_to_svg_data_uri_fast,
};
use pgx2_interop::{
    export_ir_to_docx, export_ir_to_epub3, export_pages_to_docx, export_pages_to_epub3,
    export_pages_to_html5, import_docx_to_pages, import_epub3_to_pages, import_html5_to_pages,
    parse_html_or_xhtml_into_ir, read_opc_ocf_zip, write_opc_ocf_zip, DocxInspector,
    Epub3Inspector, InteropDocumentIr, XmlArena as InteropXmlArena,
};
use pgx2_layout::{LayoutConfig, LinkedThreadFlowEngine, RichTablePaginatedPlan};
use pgx2_legacy09::{
    gunzip_bytes, open_pages09_dir, open_pages09_zip_bytes, parse_pages09_xml, GzipError,
    XmlArena as Legacy09XmlArena,
};
use pgx2_model::{
    LinkedTextThreadGraph, PageSetup, PagesDocument, PagesEquation, PagesTable, ShapeAnchor,
    TableRichMetadata,
};
use pgx2_pdf::{
    export_scene_to_pdf17, Pdf17Inspector, PdfDocumentBuilder, PdfExportConfig, PdfFontTable,
    PdfValue,
};
use pgx2_query::BlockMaxWandCorpusIndex;
use pgx2_raster::{
    expand_stroke_to_path_px, rasterize_path_coverage_4x4_popcnt, render_page_into_canvas,
    render_page_scene_rgba, render_page_scene_rgba_exact_dpi, render_scene_pages_png_parallel,
    BlendMode, IncrementalPageFramebuffer, IntRectPx, PaintShader, RasterCanvas, RasterConfig,
    RasterPath2D, StrokeStylePx,
};
use pgx2_snappy::{
    compress_iwa_chunks, compress_raw, decompress_iwa_chunks, decompress_raw, inspect_iwa_stream,
    SnappyError,
};
use pgx2_table::{evaluate_tables_with_calc_dag, TableSheetModel};
use pgx2_wire::{decode_iwa_objects_with_limit, ObjectId, WireError};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

fn assert_b027<T, E: std::fmt::Display>(res: Result<T, E>, label: &str) {
    let err = match res {
        Ok(_) => panic!("{label} must reject invalid SecurityBudget"),
        Err(e) => e,
    };
    let msg = err.to_string();
    assert!(
        msg.contains("PGX2-B027"),
        "{label} expected PGX2-B027 error, got: {msg}"
    );
}

#[test]
fn invalid_budget_rejected_across_facade_container_crypto_legacy09_and_ffi() {
    let bad = SecurityBudget::invalid_for_testing();
    let valid = SecurityBudget::strict_default();
    assert_eq!(bad.validate().unwrap_err().code(), "PGX2-B027");

    let sample_bytes = build_sample_pages_bytes().expect("sample bytes");
    let mut ed = Editor::open_bytes(&sample_bytes).expect("open sample");

    assert_b027(
        Editor::open_bytes_with_budget(&sample_bytes, &bad),
        "Editor::open_bytes_with_budget",
    );
    assert_b027(
        Editor::open_bytes_with_budget_and_cancel(&sample_bytes, &bad, None),
        "Editor::open_bytes_with_budget_and_cancel",
    );
    assert_b027(
        Editor::open_template_bytes(&sample_bytes, &bad),
        "Editor::open_template_bytes",
    );
    assert_b027(
        Editor::extract_quicklook_thumbnail_bytes(&sample_bytes, &bad),
        "Editor::extract_quicklook_thumbnail_bytes",
    );
    assert_b027(
        Editor::detect_properties_plist_encrypted(&sample_bytes, &bad),
        "Editor::detect_properties_plist_encrypted",
    );
    assert_b027(
        ed.audit_media_diagnostics(&bad),
        "Editor::audit_media_diagnostics",
    );
    assert_b027(
        ed.export_docx_bytes_with_budget(None, &bad, None),
        "Editor::export_docx_bytes_with_budget",
    );
    assert_b027(
        Editor::import_docx_bytes_with_budget(b"PK\x03\x04", &bad, None),
        "Editor::import_docx_bytes_with_budget",
    );
    assert_b027(
        ed.export_epub3_bytes_with_budget(None, &bad, None),
        "Editor::export_epub3_bytes_with_budget",
    );

    let mut opt = QueryOptimizer::new();
    assert_b027(
        pgx2::open_encrypted_selective(&mut opt, &sample_bytes, "pw", &bad, true, true),
        "pgx2::open_encrypted_selective",
    );

    assert_b027(
        read_zip_entries_with_budget(&sample_bytes, &bad),
        "pgx2_container::read_zip_entries_with_budget",
    );
    assert_b027(
        extract_quicklook_thumbnail_with_budget(&sample_bytes, &bad),
        "pgx2_container::extract_quicklook_thumbnail_with_budget",
    );
    assert_b027(
        PagesPackage::open_path_with_budget(Path::new("nonexistent.pages"), &bad),
        "PagesPackage::open_path_with_budget",
    );
    assert_b027(
        PagesPackage::from_package_dir_with_budget(Path::new("nonexistent"), &bad),
        "PagesPackage::from_package_dir_with_budget",
    );
    assert_b027(
        PagesPackage::from_zip_bytes_with_budget(&sample_bytes, &bad),
        "PagesPackage::from_zip_bytes_with_budget",
    );
    assert_b027(
        PagesPackage::from_outer_entries_with_budget(Vec::new(), &bad),
        "PagesPackage::from_outer_entries_with_budget",
    );
    assert_b027(
        classify_container_bytes_with_budget(&sample_bytes, &bad),
        "classify_container_bytes_with_budget",
    );

    let (verifier, _) =
        Iwpv2Verifier::create_seeded("pw", 1000, &[7u8; 32], &valid).expect("seed verifier");
    assert_b027(verifier.derive_key("pw", &bad), "Iwpv2Verifier::derive_key");
    assert_b027(
        verifier.verify_password("pw", &bad),
        "Iwpv2Verifier::verify_password",
    );
    assert_b027(
        Iwpv2Verifier::create_os_random("pw", 1000, &bad),
        "Iwpv2Verifier::create_os_random",
    );
    assert_b027(
        Iwpv2Verifier::create_seeded("pw", 1000, &[7u8; 32], &bad),
        "Iwpv2Verifier::create_seeded",
    );
    assert_b027(
        decrypt_zip_entries_selective(&[], "pw", &bad, |_| true),
        "decrypt_zip_entries_selective",
    );
    assert_b027(
        decrypt_zip_entries_all(&[], "pw", &bad),
        "decrypt_zip_entries_all",
    );
    assert_b027(
        encrypt_zip_entries_os_random(&[], "pw", None, 1000, &bad),
        "encrypt_zip_entries_os_random",
    );
    assert_b027(
        encrypt_zip_entries_seeded(&[], "pw", None, 1000, &[9u8; 32], &bad),
        "encrypt_zip_entries_seeded",
    );

    assert_eq!(
        gunzip_bytes(&[0u8; 20], &bad).unwrap_err(),
        GzipError::LimitExceeded
    );
    assert_b027(
        open_pages09_zip_bytes(&sample_bytes, &bad),
        "open_pages09_zip_bytes",
    );
    assert_b027(
        open_pages09_dir(Path::new("nonexistent"), &bad),
        "open_pages09_dir",
    );
    assert_b027(
        parse_pages09_xml("<sl:document/>", &bad),
        "parse_pages09_xml",
    );
    assert_b027(
        Legacy09XmlArena::parse("<root/>", &bad),
        "Legacy09XmlArena::parse",
    );
    let arena09 = Legacy09XmlArena::parse("<root/>", &valid).expect("valid xml");
    assert_b027(
        arena09.resolve_ref_node(arena09.root, &bad),
        "Legacy09XmlArena::resolve_ref_node",
    );

    let ffi = FfiHandleArena::new(16);
    assert_eq!(
        ffi.open_document_bytes(&sample_bytes, &bad, None)
            .unwrap_err(),
        Pgx2StatusCode::BudgetViolation
    );
    let corpus_h = ffi.create_corpus_index().expect("corpus handle");
    assert_eq!(
        ffi.index_document_into_corpus(corpus_h, "doc", "t", "b", &bad),
        Pgx2StatusCode::BudgetViolation
    );
}

#[test]
fn invalid_budget_rejected_across_image_font_interop_raster_pdf_and_subcrates() {
    let bad = SecurityBudget::invalid_for_testing();
    let valid = SecurityBudget::strict_default();

    let raw_snappy = compress_raw(b"pgx2");
    assert!(matches!(
        decompress_raw(&raw_snappy, 0),
        Err(SnappyError::DecompressedLimitExceeded { limit: 0, .. })
    ));
    let framed_iwa = compress_iwa_chunks(b"pgx2");
    assert!(matches!(
        inspect_iwa_stream(&framed_iwa, 0),
        Err(SnappyError::DecompressedLimitExceeded { limit: 0, .. })
    ));
    assert!(matches!(
        decompress_iwa_chunks(&framed_iwa, 0),
        Err(SnappyError::DecompressedLimitExceeded { limit: 0, .. })
    ));
    assert!(matches!(
        decode_iwa_objects_with_limit(&framed_iwa, 0),
        Err(WireError::Snappy(SnappyError::DecompressedLimitExceeded {
            limit: 0,
            ..
        }))
    ));

    assert_b027(decode_image(b"", &bad), "decode_image");
    assert_b027(
        decode_image_with_diagnostics(b"", &bad),
        "decode_image_with_diagnostics",
    );
    assert_b027(
        decode_image_or_passthrough_placeholder(b"", &bad),
        "decode_image_or_passthrough_placeholder",
    );
    assert_b027(probe_image_header(b"", &bad), "probe_image_header");
    assert_b027(inspect_heif_container(b"", &bad), "inspect_heif_container");
    assert_b027(decode_png(b"", &bad), "decode_png");
    assert_b027(decode_jpeg(b"", &bad), "decode_jpeg");
    assert_b027(decode_gif(b"", &bad), "decode_gif");
    assert_b027(decode_gif_animation(b"", &bad), "decode_gif_animation");
    assert_b027(decode_tiff(b"", &bad), "decode_tiff");
    assert_b027(decode_bmp(b"", &bad), "decode_bmp");
    assert_b027(
        raw_bytes_to_svg_data_uri_fast(b"", &bad),
        "raw_bytes_to_svg_data_uri_fast",
    );

    assert_b027(
        SfntDirectory::parse_at(b"", 0, &bad),
        "SfntDirectory::parse_at",
    );
    assert_b027(TtcDirectory::parse(b"", &bad), "TtcDirectory::parse");
    assert_b027(
        FontFace::from_vec(Vec::new(), 0, &bad),
        "FontFace::from_vec",
    );
    assert_b027(FontFace::from_bytes(b"", 0, &bad), "FontFace::from_bytes");
    assert_b027(
        FontFace::load_path(Path::new("no.ttf"), 0, &bad),
        "FontFace::load_path",
    );
    assert_b027(
        FontFace::load_preferred_face(Path::new("no.ttf"), "Carlito", &bad),
        "FontFace::load_preferred_face",
    );
    assert_b027(
        FontFace::from_arc(Arc::new(Vec::new()), 0, &bad),
        "FontFace::from_arc",
    );
    assert_b027(
        FontFace::from_arc_matching(Arc::new(Vec::new()), "Carlito", &bad),
        "FontFace::from_arc_matching",
    );
    let mut reg = FontRegistry::with_system_defaults(&bad);
    assert!(reg.face(0).is_none());
    assert_eq!(reg.load_font_dir(Path::new("assets/fonts"), &bad), 0);
    assert!(FontRegistry::discover_default_unicode_face(&bad).is_none());
    assert_b027(
        reg.register_font_bytes(Vec::new(), 0, &bad),
        "FontRegistry::register_font_bytes",
    );
    assert_b027(
        reg.register_font_collection_bytes(Vec::new(), &bad),
        "FontRegistry::register_font_collection_bytes",
    );

    let mut doc = PagesDocument::new_blank_korean_a4("Budget test").expect("blank doc");
    let ir = InteropDocumentIr::extract_from_pages(&mut doc, None, &valid).expect("ir");
    assert_b027(DocxInspector::inspect(b"", &bad), "DocxInspector::inspect");
    assert_b027(
        export_pages_to_docx(&mut doc, None, &bad),
        "export_pages_to_docx",
    );
    assert_b027(export_ir_to_docx(&ir, &bad), "export_ir_to_docx");
    assert_b027(import_docx_to_pages(b"", &bad), "import_docx_to_pages");
    assert_b027(
        Epub3Inspector::inspect(b"", &bad),
        "Epub3Inspector::inspect",
    );
    assert_b027(
        export_pages_to_epub3(&mut doc, None, &bad),
        "export_pages_to_epub3",
    );
    assert_b027(export_ir_to_epub3(&ir, &bad), "export_ir_to_epub3");
    assert_b027(import_epub3_to_pages(b"", &bad), "import_epub3_to_pages");
    assert_b027(
        export_pages_to_html5(&mut doc, None, &bad),
        "export_pages_to_html5",
    );
    assert_b027(
        import_html5_to_pages("<p>a</p>", &bad),
        "import_html5_to_pages",
    );
    assert_b027(
        parse_html_or_xhtml_into_ir("<p>a</p>", true, &bad),
        "parse_html_or_xhtml_into_ir",
    );
    assert_b027(
        InteropDocumentIr::extract_from_pages(&mut doc, None, &bad),
        "InteropDocumentIr::extract_from_pages",
    );
    assert_b027(
        ir.materialize_into_pages(&bad),
        "InteropDocumentIr::materialize_into_pages",
    );
    assert_b027(
        ir.parse_equation_ast("x+1", &bad),
        "InteropDocumentIr::parse_equation_ast",
    );
    assert_b027(
        InteropXmlArena::parse_xml("<p/>", true, &bad),
        "InteropXmlArena::parse_xml",
    );
    assert_b027(write_opc_ocf_zip(&[], &bad), "write_opc_ocf_zip");
    assert_b027(read_opc_ocf_zip(b"", &bad), "read_opc_ocf_zip");

    let sample_bytes = build_sample_pages_bytes().expect("sample");
    let mut ed = Editor::open_bytes(&sample_bytes).expect("open");
    let (scene, _) = ed.layout(pgx2::Dpi::Css96).expect("layout");
    let page0 = &scene.pages[0];
    let rcfg = RasterConfig::default();
    let mut canvas = RasterCanvas::new_rgba(16, 16, 96, ColorRgba8::WHITE, &valid).expect("canvas");
    let rect_path = RasterPath2D::rect_px(1.0, 1.0, 4.0, 4.0);
    assert_b027(
        RasterCanvas::new_rgba(16, 16, 96, ColorRgba8::WHITE, &bad),
        "RasterCanvas::new_rgba",
    );
    assert_b027(
        RasterCanvas::new_rgba_exact_dpi(16, 16, 96.0, ColorRgba8::WHITE, &bad),
        "RasterCanvas::new_rgba_exact_dpi",
    );
    assert_b027(
        render_page_into_canvas(&mut canvas, page0, &rcfg, &bad),
        "render_page_into_canvas",
    );
    assert_b027(
        render_page_scene_rgba(page0, &rcfg, &bad),
        "render_page_scene_rgba",
    );
    assert_b027(
        render_page_scene_rgba_exact_dpi(page0, 96.0, &rcfg, &bad),
        "render_page_scene_rgba_exact_dpi",
    );
    assert_b027(
        IncrementalPageFramebuffer::new_for_page(page0, &rcfg, &bad),
        "IncrementalPageFramebuffer::new_for_page",
    );
    let (mut tiled, _) =
        IncrementalPageFramebuffer::new_for_page(page0, &rcfg, &valid).expect("tiled");
    assert_b027(
        tiled.update_page_incremental(page0, &rcfg, &bad),
        "IncrementalPageFramebuffer::update_page_incremental",
    );
    assert_b027(
        render_scene_pages_png_parallel(&scene, &rcfg, &bad),
        "render_scene_pages_png_parallel",
    );
    assert_b027(
        expand_stroke_to_path_px(&rect_path, &StrokeStylePx::solid(1.0), &bad),
        "expand_stroke_to_path_px",
    );
    assert_b027(
        canvas.push_clip_path(&rect_path, FillRule::NonZero, &bad),
        "RasterCanvas::push_clip_path",
    );
    assert_b027(
        canvas.fill_path(
            &rect_path,
            FillRule::NonZero,
            &PaintShader::Solid(ColorRgba8::BLACK),
            BlendMode::SrcOver,
            &bad,
        ),
        "RasterCanvas::fill_path",
    );
    assert_b027(
        canvas.stroke_path(
            &rect_path,
            &StrokeStylePx::solid(1.0),
            &PaintShader::Solid(ColorRgba8::BLACK),
            BlendMode::SrcOver,
            &bad,
        ),
        "RasterCanvas::stroke_path",
    );
    assert_b027(
        canvas.draw_drop_shadow(
            &rect_path,
            FillRule::NonZero,
            &DropShadowSpec::default(),
            &bad,
        ),
        "RasterCanvas::draw_drop_shadow",
    );
    assert_b027(
        rect_path.flatten_segments_px(0.5, true, &bad),
        "RasterPath2D::flatten_segments_px",
    );
    assert_b027(
        rasterize_path_coverage_4x4_popcnt(
            &rect_path,
            FillRule::NonZero,
            IntRectPx::new(0, 0, 8, 8),
            &bad,
        ),
        "rasterize_path_coverage_4x4_popcnt",
    );

    let mut pdf_builder = PdfDocumentBuilder::new(true);
    let cmap = PdfFontTable::with_font_bytes(b"", &bad);
    assert!(cmap.build_subset_truetype_sfnt(None, &bad).0.is_empty());
    let _ = PdfFontTable::with_system_or_injected_font(None, &bad);
    assert_b027(
        cmap.register_pdf_font_resources(&mut pdf_builder, None, &bad),
        "PdfFontTable::register_pdf_font_resources",
    );
    assert_b027(
        pdf_builder.reserve_id(&bad),
        "PdfDocumentBuilder::reserve_id",
    );
    assert_b027(
        pdf_builder.add_value(PdfValue::Null, &bad),
        "PdfDocumentBuilder::add_value",
    );
    assert_b027(
        pdf_builder.add_stream(Vec::new(), Vec::new(), false, &bad),
        "PdfDocumentBuilder::add_stream",
    );
    assert_b027(
        pdf_builder.add_deduped_stream(0, Vec::new(), Vec::new(), false, &bad),
        "PdfDocumentBuilder::add_deduped_stream",
    );
    assert_b027(
        Pdf17Inspector::inspect(b"%PDF-1.7", &bad),
        "Pdf17Inspector::inspect",
    );
    assert_b027(
        export_scene_to_pdf17(&scene, &[], &PdfExportConfig::default(), &bad),
        "export_scene_to_pdf17",
    );

    assert_b027(parse_formula_ast("=1+2", &bad), "parse_formula_ast");
    assert_b027(
        CompiledFormula::compile_str("=1+2", &bad),
        "CompiledFormula::compile_str",
    );
    let prog = CompiledFormula::compile_str("=1+2", &valid).expect("compile");
    struct EmptyResolver;
    impl CellResolver for EmptyResolver {
        fn current_table_name(&self) -> &str {
            "T"
        }
        fn table_dimensions(&self, _table_name: Option<&str>) -> Option<(u32, u32)> {
            Some((2, 2))
        }
        fn resolve_cell(&self, _table_name: Option<&str>, _coord: CellCoord) -> CalcValue {
            CalcValue::Empty
        }
    }
    let mut steps = 0usize;
    assert_eq!(
        prog.execute_checked(CellCoord::new(0, 0), &EmptyResolver, &mut steps, &bad)
            .unwrap_err()
            .code(),
        "PGX2-B027"
    );
    assert_b027(CalcTableSheet::new("S", 2, 2, &bad), "CalcTableSheet::new");

    let mut chart = ChartSpec::new("C", ChartKind::ColumnClustered, 200.0, 100.0);
    assert_b027(chart.validate_budget(&bad), "ChartSpec::validate_budget");
    assert_b027(
        chart.bind_from_table_sheets(&[], &bad),
        "ChartSpec::bind_from_table_sheets",
    );
    assert_b027(solve_chart_layout(&chart, &bad), "solve_chart_layout");
    assert_b027(
        bind_and_render_chart_svg(&mut chart, &[], 96, &bad),
        "bind_and_render_chart_svg",
    );

    let dlayer = DrawableSceneLayer::new();
    assert!(dlayer.validate_budget(&bad).is_err());

    assert_b027(parse_latex_equation("x^2", &bad), "parse_latex_equation");
    assert_b027(
        compile_latex_equation("x^2", 12.0, true, 0xFF, &bad),
        "compile_latex_equation",
    );
    assert_b027(
        parse_mathml_equation("<math><mi>x</mi></math>", &bad),
        "parse_mathml_equation",
    );
    assert_b027(
        compile_mathml_equation("<math><mi>x</mi></math>", 12.0, 0xFF, &bad),
        "compile_mathml_equation",
    );

    let thread_graph = LinkedTextThreadGraph::default();
    assert_b027(
        thread_graph.validate_budget(&bad),
        "LinkedTextThreadGraph::validate_budget",
    );
    let mut word_cache = pgx2_shaping::ShapingWordCache::default();
    assert_b027(
        LinkedThreadFlowEngine::flow_all_threads(
            &thread_graph,
            &BTreeMap::new(),
            &LayoutConfig::default(),
            &mut word_cache,
            &bad,
        ),
        "LinkedThreadFlowEngine::flow_all_threads",
    );

    let tbl = PagesTable {
        attachment_id: ObjectId(1),
        table_info_id: ObjectId(2),
        table_model_id: ObjectId(3),
        tile_id: ObjectId(4),
        string_table_id: ObjectId(5),
        anchor_utf16: 0,
        name: "T".to_string(),
        rows: 2,
        cols: 2,
        header_rows: 1,
        repeat_header_rows: false,
        col_widths_pt: vec![100.0, 100.0],
        default_row_height_pt: 20.0,
        cells: BTreeMap::new(),
        ext: TableRichMetadata::default(),
    };
    assert_b027(tbl.to_sheet_model(&bad), "PagesTable::to_sheet_model");
    assert_b027(
        RichTablePaginatedPlan::build(&tbl, &PageSetup::default(), 0.0, &bad),
        "RichTablePaginatedPlan::build",
    );

    assert_b027(
        PagesDocument::open_zip_bytes_with_budget(&sample_bytes, &bad),
        "PagesDocument::open_zip_bytes_with_budget",
    );
    assert_b027(
        doc.table_sheet_models(&bad),
        "PagesDocument::table_sheet_models",
    );
    assert_b027(
        doc.evaluate_all_tables(&bad),
        "PagesDocument::evaluate_all_tables",
    );
    assert_b027(
        doc.evaluate_all_charts(&bad),
        "PagesDocument::evaluate_all_charts",
    );
    assert_b027(
        doc.probe_all_media_headers(false, &bad),
        "PagesDocument::probe_all_media_headers",
    );
    assert_b027(
        doc.decode_media_raster("missing.png", &bad),
        "PagesDocument::decode_media_raster",
    );
    assert_b027(
        PagesEquation::from_latex(
            ObjectId(10),
            ShapeAnchor::PageFloating { page_index: 0 },
            "x",
            false,
            12.0,
            0xFF,
            &bad,
        ),
        "PagesEquation::from_latex",
    );
    assert_b027(
        PagesEquation::from_mathml(
            ObjectId(11),
            ShapeAnchor::PageFloating { page_index: 0 },
            "<math><mi>x</mi></math>",
            12.0,
            0xFF,
            &bad,
        ),
        "PagesEquation::from_mathml",
    );
    let eq = PagesEquation::from_latex(
        ObjectId(12),
        ShapeAnchor::PageFloating { page_index: 0 },
        "x",
        false,
        12.0,
        0xFF,
        &valid,
    )
    .expect("eq");
    assert_b027(eq.typeset(&bad), "PagesEquation::typeset");

    let mut idx = BlockMaxWandCorpusIndex::new();
    assert_b027(
        idx.index_pages_document("k", &mut doc, &bad),
        "BlockMaxWandCorpusIndex::index_pages_document",
    );
    assert_b027(
        idx.index_text_document("k", "t", "b", &bad),
        "BlockMaxWandCorpusIndex::index_text_document",
    );

    assert_b027(
        TableSheetModel::new("T", 2, 2, &bad),
        "TableSheetModel::new",
    );
    let mut sheet = TableSheetModel::new("T", 2, 2, &valid).expect("sheet");
    assert_b027(
        sheet.set_cell_formula(CellCoord::new(0, 0), "=1+1", &bad),
        "TableSheetModel::set_cell_formula",
    );
    sheet.sort_body_rows(&[], &bad);
    let packed = sheet.pack_bnc_v5_tiles();
    assert_b027(
        TableSheetModel::unpack_bnc_v5_tiles(&packed, &bad),
        "TableSheetModel::unpack_bnc_v5_tiles",
    );
    let mut sheets = vec![sheet];
    assert_b027(
        evaluate_tables_with_calc_dag(&mut sheets, &bad),
        "evaluate_tables_with_calc_dag",
    );
    assert_eq!(
        BudgetViolation::InvalidBudgetConfiguration {
            field: "test",
            detail: "test",
        }
        .code(),
        "PGX2-B027"
    );
}
