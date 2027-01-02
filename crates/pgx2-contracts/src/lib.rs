#![forbid(unsafe_code)]

//! Shared fixed-point geometry (`Q26Pt`, `Affine2DQ26`), `SecurityBudget`, and error contracts.
//!
//! ```
//! use pgx2_contracts::{PgMicroPt, SecurityBudget};
//!
//! let budget = SecurityBudget::strict_default();
//! assert!(budget.check_xml_depth(32).is_ok());
//! assert!(budget.check_xml_depth(512).is_err());
//! assert_eq!(PgMicroPt::ONE_INCH.to_pixels_round(96), 96);
//! ```

mod budget;
mod color;
mod geometry;
mod manifest;

pub use budget::{BudgetViolation, SecurityBudget};
#[doc(hidden)]
pub use color::display_p3_to_srgb;
#[doc(hidden)]
pub use geometry::{
    cos_deg_f32_q16, cos_deg_tenths_q16, sin_deg_f32_q16, sin_deg_tenths_q16, EMU_PER_PT,
    MICRO_PT_PER_INCH, MICRO_PT_PER_PT, Q16_ONE, Q26_SCALE, TWIPS_PER_PT,
};
pub use geometry::{Affine2DQ26, PgMicroPt, PointQ26, Q26Pt, RectQ26, SizeQ26};
#[doc(hidden)]
pub use manifest::{fnv1a64_fingerprint, CliCommandSpec, WorkCapsule};
pub use manifest::{ContainerFormatKind, EngineCapabilityManifest, WaveDescriptor, WaveStatus};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn micro_pt_cross_format_unit_conversions_are_exact() {
        let a4_width = PgMicroPt::from_mm(210.0);
        assert_eq!(a4_width.0, 59_528);
        assert!((a4_width.to_mm() - 210.0).abs() < 0.01);

        let pt12 = PgMicroPt::from_int_pt(12);
        assert_eq!(pt12.to_twips(), 240);
        assert_eq!(PgMicroPt::from_twips(240), pt12);
        assert_eq!(pt12.to_emu(), 152_400);
        assert_eq!(PgMicroPt::from_emu(152_400), pt12);
        assert_eq!(pt12.to_q26(), Q26Pt(12 * 64));
        assert_eq!(pt12.to_q26().to_micro_pt(), pt12);

        let inch = PgMicroPt::ONE_INCH;
        assert_eq!(inch.to_pixels_round(72), 72);
        assert_eq!(inch.to_pixels_round(96), 96);
        assert_eq!(inch.to_pixels_round(144), 144);
        assert_eq!(inch.to_pixels_round(300), 300);
        assert_eq!(inch.to_pixels_round(600), 600);
    }

    #[test]
    fn affine2d_rotated_bounding_box_matches_iwork_45_degree_square() {
        let box_100 = RectQ26::from_pt_xywh(0.0, 0.0, 100.0, 100.0);
        let pivot = box_100.center();
        let rot45 = Affine2DQ26::rotation_deg_around(45.0, pivot);
        let aabb = rot45.transformed_aabb(box_100);
        let w = aabb.width().to_pt_f32();
        let h = aabb.height().to_pt_f32();
        assert!((w - 141.421).abs() < 0.15, "w={}", w);
        assert!((h - 141.421).abs() < 0.15, "h={}", h);

        let rot90 = Affine2DQ26::rotation_deg_around(90.0, PointQ26::from_pt_f32(50.0, 25.0));
        let rect_100x50 = RectQ26::from_pt_xywh(0.0, 0.0, 100.0, 50.0);
        let aabb90 = rot90.transformed_aabb(rect_100x50);
        assert!((aabb90.width().to_pt_f32() - 50.0).abs() < 0.05);
        assert!((aabb90.height().to_pt_f32() - 100.0).abs() < 0.05);

        let rot_inv = Affine2DQ26::rotation_deg_around(-45.0, pivot);
        let roundtrip = rot45.compose(rot_inv);
        let p = PointQ26::from_pt_f32(13.5, 87.25);
        let p2 = roundtrip.transform_point(p);
        assert!((p2.x.0 - p.x.0).abs() <= 2);
        assert!((p2.y.0 - p.y.0).abs() <= 2);
    }

    #[test]
    fn rect_band_mask_and_security_budgets_enforce_limits() {
        let page_h = Q26Pt::from_int_pt(800);
        let r = RectQ26::from_pt_xywh(50.0, 200.0, 100.0, 200.0);
        let mask = r.vertical_band_mask_64(page_h);
        assert_ne!(mask, 0);
        assert_eq!(mask & 0xFFFF, 0);
        assert_ne!((mask >> 16) & 0xFFFF, 0);

        let budget = SecurityBudget::strict_default();
        assert!(budget.validate().is_ok());
        assert!(SecurityBudget::batch_corpus().validate().is_ok());
        assert_eq!(
            budget.try_with_max_zip_entries(0).unwrap_err().code(),
            "PGX2-B027"
        );
        assert_eq!(
            budget.try_with_pbkdf2_bounds(500, 100).unwrap_err().code(),
            "PGX2-B027"
        );
        let tightened = budget.with_max_total_bytes(1024);
        assert!(tightened.max_entry_bytes() <= tightened.max_total_bytes());
        assert!(tightened.validate().is_ok());
        assert!(budget.check_pbkdf2_iterations(100_000).is_ok());
        assert_eq!(
            budget.check_pbkdf2_iterations(0).unwrap_err().code(),
            "PGX2-B004"
        );
        assert_eq!(
            budget
                .check_pbkdf2_iterations(9_000_000)
                .unwrap_err()
                .code(),
            "PGX2-B004"
        );
        assert_eq!(budget.check_xml_depth(300).unwrap_err().code(), "PGX2-B005");
        assert_eq!(budget.check_idref_hops(33).unwrap_err().code(), "PGX2-B008");
    }

    #[test]
    fn engine_capability_manifest_tracks_all_ten_waves() {
        let m = EngineCapabilityManifest::current();
        assert_eq!(m.waves.len(), 11);
        assert_eq!(m.total_waves, 10);
        assert!(m.zero_external_crates);
        assert!(m.forbid_unsafe_code);
        assert!(ContainerFormatKind::EncryptedIwpv2Zip.is_encrypted());
        assert!(ContainerFormatKind::LegacyPages09XmlGzZip.is_legacy_09());
    }
}
