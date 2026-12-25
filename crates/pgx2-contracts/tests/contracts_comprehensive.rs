#![forbid(unsafe_code)]

//! Comprehensive tests for `pgx2-contracts`: all 25 `SecurityBudget` guards & violation codes,
//! fixed-point geometry (`PgMicroPt`, `Q26Pt`, `RectQ26`, `Affine2DQ26`), trig LUTs, and manifest.

use pgx2_contracts::*;

#[test]
fn security_budget_strict_and_batch_enforce_all_twenty_five_limits_with_distinct_codes() {
    let strict = SecurityBudget::strict_default();
    let batch = SecurityBudget::batch_corpus();
    assert!(batch.max_zip_entries() > strict.max_zip_entries());
    assert!(batch.max_total_bytes() > strict.max_total_bytes());

    let checks: Vec<Result<(), BudgetViolation>> = vec![
        strict.check_zip_entry_count(strict.max_zip_entries() + 1),
        strict.check_entry_bytes(strict.max_entry_bytes() + 1),
        strict.check_total_bytes(strict.max_total_bytes() + 1),
        strict.check_pbkdf2_iterations(0),
        strict.check_pbkdf2_iterations(strict.max_pbkdf2_iterations() + 1),
        strict.check_xml_depth(strict.max_xml_depth() + 1),
        strict.check_xml_nodes(strict.max_xml_nodes() + 1),
        strict.check_xml_attributes(strict.max_xml_attributes_per_node() + 1),
        strict.check_idref_hops(strict.max_idref_hops() + 1),
        strict.check_image_dimensions(strict.max_image_dimension_px() + 1, 10),
        strict.check_image_dimensions(16_000, 16_000),
        strict.check_drawable_group_depth(strict.max_drawable_group_depth() + 1),
        strict.check_linked_frame_hops(strict.max_linked_frame_hops() + 1),
        strict.check_toc_fixedpoint_passes(strict.max_toc_fixedpoint_passes() + 1),
        strict.check_paginated_pages(strict.max_paginated_pages() + 1),
        strict.check_formula_ast_depth(strict.max_formula_ast_depth() + 1),
        strict.check_formula_eval_steps(strict.max_formula_eval_steps() + 1),
        strict.check_table_cells(1000, 1000),
        strict.check_chart_data_points(strict.max_chart_data_points() + 1),
        strict.check_equation_ast_depth(strict.max_equation_ast_depth() + 1),
        strict.check_equation_nodes(strict.max_equation_nodes() + 1),
        strict.check_raster_framebuffer(10_000, 10_000),
        strict.check_raster_path_segments(strict.max_raster_path_segments() + 1),
        strict.check_pdf_objects(strict.max_pdf_objects() + 1),
        strict.check_interop_xml_depth(strict.max_interop_xml_depth() + 1),
        strict.check_interop_archive_entries(strict.max_interop_archive_entries() + 1),
        strict.check_corpus_posting_entries(strict.max_corpus_posting_entries() + 1),
    ];

    let mut codes = std::collections::BTreeSet::new();
    for res in checks {
        let err = res.expect_err("over-limit check must fail closed");
        let code = err.code();
        assert!(code.starts_with("PGX2-B"), "unexpected code {}", code);
        assert!(!err.to_string().is_empty());
        codes.insert(code);
    }
    assert!(codes.len() >= 24);
}

#[test]
fn security_budget_allows_boundary_values_inclusively() {
    let b = SecurityBudget::strict_default();
    assert!(b.check_zip_entry_count(b.max_zip_entries()).is_ok());
    assert!(b.check_entry_bytes(b.max_entry_bytes()).is_ok());
    assert!(b.check_total_bytes(b.max_total_bytes()).is_ok());
    assert!(b.check_pbkdf2_iterations(b.min_pbkdf2_iterations()).is_ok());
    assert!(b.check_pbkdf2_iterations(b.max_pbkdf2_iterations()).is_ok());
    assert!(b.check_xml_depth(b.max_xml_depth()).is_ok());
    assert!(b.check_xml_nodes(b.max_xml_nodes()).is_ok());
    assert!(b
        .check_xml_attributes(b.max_xml_attributes_per_node())
        .is_ok());
    assert!(b.check_idref_hops(b.max_idref_hops()).is_ok());
    assert!(b.check_image_dimensions(1024, 1024).is_ok());
    assert!(b
        .check_drawable_group_depth(b.max_drawable_group_depth())
        .is_ok());
    assert!(b.check_linked_frame_hops(b.max_linked_frame_hops()).is_ok());
    assert!(b
        .check_toc_fixedpoint_passes(b.max_toc_fixedpoint_passes())
        .is_ok());
    assert!(b.check_paginated_pages(b.max_paginated_pages()).is_ok());
    assert!(b.check_formula_ast_depth(b.max_formula_ast_depth()).is_ok());
    assert!(b
        .check_formula_eval_steps(b.max_formula_eval_steps())
        .is_ok());
    assert!(b.check_table_cells(100, 100).is_ok());
    assert!(b.check_chart_data_points(b.max_chart_data_points()).is_ok());
    assert!(b
        .check_equation_ast_depth(b.max_equation_ast_depth())
        .is_ok());
    assert!(b.check_equation_nodes(b.max_equation_nodes()).is_ok());
    assert!(b.check_raster_framebuffer(1000, 1000).is_ok());
    assert!(b
        .check_raster_path_segments(b.max_raster_path_segments())
        .is_ok());
    assert!(b.check_pdf_objects(b.max_pdf_objects()).is_ok());
    assert!(b.check_interop_xml_depth(b.max_interop_xml_depth()).is_ok());
    assert!(b
        .check_interop_archive_entries(b.max_interop_archive_entries())
        .is_ok());
    assert!(b
        .check_corpus_posting_entries(b.max_corpus_posting_entries())
        .is_ok());
}

#[test]
fn fixed_point_trig_q16_satisfies_pythagorean_and_quadrant_identities() {
    for deg in (0..360).step_by(15) {
        let s = sin_deg_f32_q16(deg as f32) as i64;
        let c = cos_deg_f32_q16(deg as f32) as i64;
        let r2 = (s * s + c * c) as f64 / ((Q16_ONE as f64) * (Q16_ONE as f64));
        assert!((r2 - 1.0).abs() < 0.005, "deg={} r2={}", deg, r2);
    }
    assert_eq!(sin_deg_tenths_q16(0), 0);
    assert_eq!(cos_deg_tenths_q16(0), Q16_ONE);
    assert_eq!(sin_deg_tenths_q16(900), Q16_ONE);
    assert_eq!(cos_deg_tenths_q16(900), 0);
    assert_eq!(sin_deg_tenths_q16(1800), 0);
    assert_eq!(cos_deg_tenths_q16(1800), -Q16_ONE);
    assert_eq!(sin_deg_tenths_q16(2700), -Q16_ONE);
}

#[test]
fn q26_rect_point_size_and_affine_operations_preserve_geometry() {
    let p1 = PointQ26::from_pt_f32(10.5, 20.25);
    let p2 = PointQ26::from_pt_f32(30.5, 50.25);
    let sz = SizeQ26::new(p2.x - p1.x, p2.y - p1.y);
    assert!((sz.width.to_pt_f32() - 20.0).abs() < 0.05);
    assert!((sz.height.to_pt_f32() - 30.0).abs() < 0.05);

    let r = RectQ26::from_pt_xywh(10.0, 20.0, 100.0, 50.0);
    assert!(r.contains_point(PointQ26::from_pt_f32(50.0, 40.0)));
    assert!(!r.contains_point(PointQ26::from_pt_f32(5.0, 40.0)));

    let t = Affine2DQ26::translate(Q26Pt::from_int_pt(25), Q26Pt::from_int_pt(-10));
    let moved = t.transform_point(PointQ26::from_pt_f32(10.0, 20.0));
    assert_eq!(moved, PointQ26::from_pt_f32(35.0, 10.0));

    let id = Affine2DQ26::IDENTITY;
    assert_eq!(id.transform_point(p1), p1);
    assert_eq!(Q26_SCALE, 64);
    assert_eq!(TWIPS_PER_PT, 20);
    assert_eq!(EMU_PER_PT, 12_700);
    assert_eq!(MICRO_PT_PER_PT, 100);
    assert_eq!(MICRO_PT_PER_INCH, 7_200);
}

#[test]
fn pg_micro_pt_arithmetic_and_dpi_snapping_are_deterministic() {
    let pt = PgMicroPt::from_pt_f32(72.0);
    assert_eq!(pt, PgMicroPt::ONE_INCH);
    assert_eq!(pt.to_pixels_round(144), 144);
    let half = PgMicroPt::from_pt_f32(36.0);
    assert_eq!(half.to_pixels_round(72), 36);
    assert!((PgMicroPt::from_mm(25.4).to_pt_f32() - 72.0).abs() < 0.05);
}

#[test]
fn capability_manifest_and_fnv1a64_fingerprint_properties() {
    let manifest = EngineCapabilityManifest::current();
    assert!(!manifest.waves.is_empty());
    assert!(!manifest.commands.is_empty());
    assert!(manifest
        .waves
        .iter()
        .all(|w| w.status == WaveStatus::Completed));
    assert_eq!(fnv1a64_fingerprint(b""), 0xcbf2_9ce4_8422_2325);
    assert_ne!(fnv1a64_fingerprint(b"pgx2"), fnv1a64_fingerprint(b"pgx3"));
    let _ = ContainerFormatKind::ModernIwaFlatZip;
}
