#![forbid(unsafe_code)]

use crate::FpPt;

/// Enumerates `Dpi` variants for `pixel_grid`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dpi {
    Points72,
    Css96,
    Retina144,
    Print300,
    Custom(u16),
}

impl Dpi {
    /// Executes `ppi` on `Dpi`.
    #[inline]
    pub fn ppi(self) -> i32 {
        match self {
            Dpi::Points72 => 72,
            Dpi::Css96 => 96,
            Dpi::Retina144 => 144,
            Dpi::Print300 => 300,
            Dpi::Custom(v) => (v.max(36)) as i32,
        }
    }

    /// Executes `pt_to_px_round` on `Dpi`.
    #[inline]
    pub fn pt_to_px_round(self, pt: FpPt) -> i32 {
        let num = (pt.0 as i64) * (self.ppi() as i64);
        let den = 72i64 * (FpPt::SCALE as i64);
        if num >= 0 {
            ((num + den / 2) / den) as i32
        } else {
            ((num - den / 2) / den) as i32
        }
    }

    /// Executes `pt_to_px_f32` on `Dpi`.
    #[inline]
    pub fn pt_to_px_f32(self, pt: FpPt) -> f32 {
        ((pt.0 as f32) * (self.ppi() as f32)) / (72.0 * (FpPt::SCALE as f32))
    }

    /// Executes `hairline_center_px` on `Dpi`.
    #[inline]
    pub fn hairline_center_px(self, pt: FpPt) -> f32 {
        (self.pt_to_px_round(pt) as f32) + 0.5
    }
}

/// Computes or performs `distribute_justify_glue_q26` in `pixel_grid`.
pub fn distribute_justify_glue_q26(total_slack_q26: i32, gap_count: usize) -> Vec<i32> {
    if gap_count == 0 || total_slack_q26 <= 0 {
        return vec![0; gap_count];
    }
    let n = gap_count as i32;
    let base = total_slack_q26 / n;
    let rem = total_slack_q26 % n;
    let mut err = 0i32;
    let mut out = Vec::with_capacity(gap_count);
    for _ in 0..gap_count {
        err += rem;
        if err >= n {
            err -= n;
            out.push(base + 1);
        } else {
            out.push(base);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a4_pixel_dimensions_and_zero_drift_bresenham_glue() {
        let a4_w = FpPt::from_f32(595.28);
        let a4_h = FpPt::from_f32(841.89);
        assert_eq!(Dpi::Points72.pt_to_px_round(a4_w), 595);
        assert_eq!(Dpi::Points72.pt_to_px_round(a4_h), 842);
        assert_eq!(Dpi::Css96.pt_to_px_round(a4_w), 794);
        assert_eq!(Dpi::Css96.pt_to_px_round(a4_h), 1123);
        assert_eq!(Dpi::Retina144.pt_to_px_round(a4_w), 1191);
        assert_eq!(Dpi::Retina144.pt_to_px_round(a4_h), 1684);

        let glue = distribute_justify_glue_q26(137, 11);
        assert_eq!(glue.len(), 11);
        assert_eq!(glue.iter().sum::<i32>(), 137);
        assert!(glue.iter().max().unwrap() - glue.iter().min().unwrap() <= 1);
    }
}
