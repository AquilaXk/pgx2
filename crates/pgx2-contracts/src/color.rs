#![forbid(unsafe_code)]

//! Display P3 to sRGB color-space conversion helpers.

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(c: f32) -> f32 {
    let clamped = c.clamp(0.0, 1.0);
    if clamped <= 0.0031308 {
        clamped * 12.92
    } else {
        1.055 * clamped.powf(1.0 / 2.4) - 0.055
    }
}

/// Converts Display P3 RGB channels in `[0.0, 1.0]` to sRGB using linear Bradford adaptation.
///
/// Non-finite channel inputs fail closed to `0.0` before gamut mapping.
#[doc(hidden)]
pub fn display_p3_to_srgb(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let sanitize = |v: f32| -> f32 {
        if v.is_finite() {
            v.clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    let lr = srgb_to_linear(sanitize(r));
    let lg = srgb_to_linear(sanitize(g));
    let lb = srgb_to_linear(sanitize(b));
    let sr = 1.224_940_1 * lr - 0.224_940_2 * lg;
    let sg = -0.042_056_9 * lr + 1.042_057_1 * lg;
    let sb = -0.019_637_6 * lr - 0.078_636_1 * lg + 1.098_273_7 * lb;
    (linear_to_srgb(sr), linear_to_srgb(sg), linear_to_srgb(sb))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_p3_neutral_and_primaries_convert_accurately() {
        let (wr, wg, wb) = display_p3_to_srgb(1.0, 1.0, 1.0);
        assert!((wr - 1.0).abs() < 1e-4);
        assert!((wg - 1.0).abs() < 1e-4);
        assert!((wb - 1.0).abs() < 1e-4);

        let (kr, kg, kb) = display_p3_to_srgb(0.0, 0.0, 0.0);
        assert_eq!((kr, kg, kb), (0.0, 0.0, 0.0));

        let (gr, gg, gb) = display_p3_to_srgb(0.5, 0.5, 0.5);
        assert!((gr - 0.5).abs() < 1e-3);
        assert!((gg - 0.5).abs() < 1e-3);
        assert!((gb - 0.5).abs() < 1e-3);

        let (rr, rg, rb) = display_p3_to_srgb(0.85, 0.2, 0.15);
        assert!(rr > 0.85 && rr <= 1.0, "P3 red expands in sRGB: {rr}");
        assert!(rg < 0.2, "P3 red pulls green down in sRGB: {rg}");
        assert!(rb < 0.15, "P3 red pulls blue down in sRGB: {rb}");

        let (nr, ng, nb) = display_p3_to_srgb(f32::NAN, f32::INFINITY, f32::NEG_INFINITY);
        assert_eq!((nr, ng, nb), (0.0, 0.0, 0.0));
    }
}
