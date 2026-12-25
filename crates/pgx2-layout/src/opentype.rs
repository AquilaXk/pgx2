#![forbid(unsafe_code)]

use crate::FpPt;
use pgx2_contracts::{Q26Pt, SecurityBudget};
use pgx2_font::FontFace;
use std::fs;
use std::path::Path;
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct OpenTypeMetrics {
    pub family_name: String,
    pub units_per_em: u16,
    pub ascender: i16,
    pub descender: i16,
    pub line_gap: i16,
    face: FontFace,
}

impl OpenTypeMetrics {
    pub fn load_path(path: &Path, preferred_region: &str) -> Result<Self, String> {
        let data = fs::read(path).map_err(|e| e.to_string())?;
        Self::from_bytes(&data, preferred_region)
    }

    pub fn from_bytes(data: &[u8], preferred_region: &str) -> Result<Self, String> {
        let budget = SecurityBudget::batch_corpus();
        let arc = Arc::new(data.to_vec());
        let face = FontFace::from_arc_matching(Arc::clone(&arc), preferred_region, &budget)
            .or_else(|_| FontFace::from_arc_matching(arc, "", &budget))
            .map_err(|e| e.to_string())?;
        Ok(Self::from_font_face(face))
    }

    pub fn from_font_face(face: FontFace) -> Self {
        let family_name = if !face.names.effective_family().is_empty() {
            face.names.effective_family().to_string()
        } else {
            face.names.postscript_name.clone()
        };
        Self {
            family_name,
            units_per_em: face.units_per_em(),
            ascender: face.hhea.ascender,
            descender: face.hhea.descender,
            line_gap: face.hhea.line_gap,
            face,
        }
    }

    #[inline]
    pub fn inner_face(&self) -> &FontFace {
        &self.face
    }

    #[inline]
    pub fn glyph_id(&self, ch: char) -> u16 {
        self.face.glyph_id(ch)
    }

    #[inline]
    pub fn advance_q26(&self, ch: char, font_size: FpPt) -> i32 {
        self.face.char_advance_q26(ch, Q26Pt(font_size.0)).0
    }

    #[inline]
    pub fn natural_line_height_q26(&self, font_size: FpPt, multiplier_x64: i32) -> i32 {
        let span =
            ((self.ascender as i64) - (self.descender as i64) + (self.line_gap as i64)).max(1);
        let upem = (self.units_per_em.max(1)) as i64;
        let base = ((span * (font_size.0 as i64)) / upem) as i32;
        ((base.max(font_size.0) * multiplier_x64) + 32) >> 6
    }

    #[inline]
    pub fn baseline_offset_q26(&self, font_size: FpPt) -> i32 {
        let asc = (self.ascender.max(1)) as i64;
        let upem = (self.units_per_em.max(1)) as i64;
        (((asc * (font_size.0 as i64)) + (upem / 2)) / upem) as i32
    }
}
