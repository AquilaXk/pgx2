#![forbid(unsafe_code)]

use crate::aat::{KernTable, KerxTable, MorxTable};
use crate::cff::CffFontMeta;
use crate::cmap::{GlyphMap, UvsLookup};
use crate::colr_cpal::{
    CbdtCblcTable, CbdtGlyphBitmap, ColoredOutlineLayer, ColrTable, CpalTable, SbixGlyphBitmap,
    SbixStrikeGlyphMeta, SbixTable,
};
use crate::gpos_kern::GposKernTable;
use crate::gvar_subset::GvarTable;
use crate::metrics::{
    HeadTable, HheaTable, HmtxTable, MaxpTable, NameTable, Os2Table, PostTable, TrakTable,
    UnicodeRangeMask128, VheaTable, VmtxTable, VorgTable,
};
use crate::outline::{DesignGlyphOutline, GlyphOutline};
use crate::sfnt::{
    FontError, FontTableBitmask64, SfntDirectory, SfntFlavor, SfntTag, TtcDirectory,
};
use crate::truetype::{
    compute_varied_horizontal_metrics, decode_truetype_glyph_varied, LocaTable,
    TrueTypeVariationContext,
};
use crate::varfont::{AvarTable, FvarTable, HvarTable};
use pgx2_contracts::{fnv1a64_fingerprint, PointQ26, Q26Pt, SecurityBudget};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

const MAX_USER_FONT_DIR_FILES: usize = 64;
const MAX_USER_FONT_FILE_BYTES: usize = 32 * 1024 * 1024;
const MAX_USER_FONT_DIR_TOTAL_BYTES: usize = 64 * 1024 * 1024;

static SHARED_SYSTEM_REGISTRY: OnceLock<Arc<FontRegistry>> = OnceLock::new();
static SHARED_EMOJI_FACE: OnceLock<Option<FontFace>> = OnceLock::new();
static SHARED_DEFAULT_UNICODE_FACE: OnceLock<Option<(usize, FontFace)>> = OnceLock::new();
static SHARED_DEFAULT_UNICODE_BOLD_FACE: OnceLock<Option<(usize, FontFace)>> = OnceLock::new();

#[derive(Debug, Clone)]
pub struct FontFace {
    backing: Arc<Vec<u8>>,
    pub face_index: usize,
    pub fingerprint: u64,
    pub directory: SfntDirectory,
    pub names: NameTable,
    pub head: HeadTable,
    pub hhea: HheaTable,
    pub maxp: MaxpTable,
    pub os2: Option<Os2Table>,
    pub post: Option<PostTable>,
    pub hmtx: HmtxTable,
    pub cmap: GlyphMap,
    pub vhea: Option<VheaTable>,
    pub vmtx: Option<VmtxTable>,
    pub vorg: Option<VorgTable>,
    pub trak: Option<TrakTable>,
    pub loca: Option<LocaTable>,
    pub cff_meta: Option<CffFontMeta>,
    pub fvar: Option<FvarTable>,
    pub avar: Option<AvarTable>,
    pub hvar: Option<HvarTable>,
    pub gvar: Option<GvarTable>,
    pub cpal: Option<CpalTable>,
    pub colr: Option<ColrTable>,
    pub sbix: Option<SbixTable>,
    pub kern: Option<KernTable>,
    pub morx: Option<MorxTable>,
    kerx: Option<KerxTable>,
    cbdt_cblc: Option<CbdtCblcTable>,
    gpos_kern: Option<GposKernTable>,
    active_norm_coords_q14: Vec<i16>,
}

/// Exact CoreText-compatible vertical line metrics extracted from `hhea` and `OS/2`.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CoreTextVerticalMetrics {
    pub units_per_em: u16,
    pub hhea_ascender: i16,
    pub hhea_descender: i16,
    pub hhea_line_gap: i16,
    pub typo_ascender: Option<i16>,
    pub typo_descender: Option<i16>,
    pub typo_line_gap: Option<i16>,
    pub use_typo_metrics: bool,
    pub effective_ascender: i16,
    pub effective_descender: i16,
    pub effective_line_gap: i16,
}

impl CoreTextVerticalMetrics {
    /// Total vertical line span in design units using the effective (`OS/2` typo or `hhea`) metrics.
    #[inline]
    pub const fn natural_line_span_units(self) -> i32 {
        (self.effective_ascender as i32) - (self.effective_descender as i32)
            + (self.effective_line_gap as i32)
    }

    /// Total vertical line span in design units strictly from `hhea`.
    #[inline]
    pub const fn hhea_line_span_units(self) -> i32 {
        (self.hhea_ascender as i32) - (self.hhea_descender as i32) + (self.hhea_line_gap as i32)
    }

    /// Converts design units into `Q26Pt` at `font_size`.
    #[inline]
    pub const fn units_to_q26(self, units: i32, font_size: Q26Pt) -> Q26Pt {
        let upem = if self.units_per_em == 0 {
            1i64
        } else {
            self.units_per_em as i64
        };
        let num = (units as i64) * (font_size.0 as i64);
        let q = if num >= 0 {
            (num + upem / 2) / upem
        } else {
            (num - upem / 2) / upem
        };
        Q26Pt(q as i32)
    }

    /// Natural single-spaced line height in `Q26Pt` for `font_size`.
    #[inline]
    pub const fn line_height_q26(self, font_size: Q26Pt) -> Q26Pt {
        let span = self.natural_line_span_units();
        let h = self
            .units_to_q26(if span < 1 { 1 } else { span }, font_size)
            .0;
        Q26Pt(if h < font_size.0 { font_size.0 } else { h })
    }

    /// Baseline offset from line top in `Q26Pt` for `font_size`.
    #[inline]
    pub const fn baseline_offset_q26(self, font_size: Q26Pt) -> Q26Pt {
        let asc = if self.effective_ascender < 1 {
            1
        } else {
            self.effective_ascender as i32
        };
        self.units_to_q26(asc, font_size)
    }
}

/// True `hmtx`-derived horizontal advance and vertical box metrics for color/`sbix` glyphs.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColorGlyphMetricsQ26 {
    pub x_advance: Q26Pt,
    pub lsb: Q26Pt,
    pub ascent: Q26Pt,
    pub descent: Q26Pt,
    pub line_height: Q26Pt,
    pub is_sbix: bool,
}

impl FontFace {
    pub fn from_vec(
        raw: Vec<u8>,
        face_index: usize,
        budget: &SecurityBudget,
    ) -> Result<Self, FontError> {
        budget.validate()?;
        Self::from_arc(Arc::new(raw), face_index, budget)
    }

    pub fn from_bytes(
        raw: &[u8],
        face_index: usize,
        budget: &SecurityBudget,
    ) -> Result<Self, FontError> {
        budget.validate()?;
        Self::from_arc(Arc::new(raw.to_vec()), face_index, budget)
    }

    pub fn load_path(
        path: &Path,
        face_index: usize,
        budget: &SecurityBudget,
    ) -> Result<Self, FontError> {
        budget.validate()?;
        let bytes = fs::read(path).map_err(|e| FontError::IoError(e.to_string()))?;
        Self::from_vec(bytes, face_index, budget)
    }

    pub fn load_preferred_face(
        path: &Path,
        preferred_query: &str,
        budget: &SecurityBudget,
    ) -> Result<Self, FontError> {
        budget.validate()?;
        let bytes = Arc::new(fs::read(path).map_err(|e| FontError::IoError(e.to_string()))?);
        Self::from_arc_matching(bytes, preferred_query, budget)
    }

    pub fn from_arc_matching(
        backing: Arc<Vec<u8>>,
        preferred_query: &str,
        budget: &SecurityBudget,
    ) -> Result<Self, FontError> {
        budget.validate()?;
        if TtcDirectory::is_ttc(&backing) {
            let ttc = TtcDirectory::parse(&backing, budget)?;
            let query_norm = canonical_font_key(preferred_query);
            let mut best_idx = 0usize;
            let mut best_score = i32::MIN;
            for (idx, &off) in ttc.face_offsets.iter().enumerate() {
                if let Ok(dir) = SfntDirectory::parse_at(&backing, off, budget) {
                    if let Some(name_raw) = dir.table_slice(&backing, SfntTag::NAME) {
                        if let Ok(nt) = NameTable::parse(name_raw) {
                            let ps = canonical_font_key(&nt.postscript_name);
                            let full = canonical_font_key(&nt.full_name);
                            let fam = canonical_font_key(nt.effective_family());
                            let sub = canonical_font_key(nt.effective_subfamily());
                            let query_has_weight = extract_explicit_weight(&query_norm).is_some()
                                || query_norm.contains("bold")
                                || query_norm.contains("italic")
                                || query_norm.contains("oblique")
                                || query_norm.contains("condensed");
                            let mut score = 0i32;
                            if !query_norm.is_empty() {
                                if ps == query_norm {
                                    score += 1200;
                                } else if full == query_norm {
                                    score += 1000;
                                } else if ps.contains(&query_norm) || full.contains(&query_norm) {
                                    score += 500;
                                } else if fam == query_norm {
                                    score += 300;
                                }
                            }
                            if !query_has_weight
                                && (sub == "regular" || sub == "roman" || sub == "book")
                            {
                                score += 40;
                            }
                            if full.contains("mono") && !query_norm.contains("mono") {
                                score -= 80;
                            }
                            if score > best_score {
                                best_score = score;
                                best_idx = idx;
                            }
                        }
                    }
                }
            }
            return Self::from_arc(backing, best_idx, budget);
        }
        Self::from_arc(backing, 0, budget)
    }

    pub fn from_arc(
        backing: Arc<Vec<u8>>,
        face_index: usize,
        budget: &SecurityBudget,
    ) -> Result<Self, FontError> {
        budget.validate()?;
        let sfnt_offset = if TtcDirectory::is_ttc(&backing) {
            let ttc = TtcDirectory::parse(&backing, budget)?;
            if face_index >= ttc.face_offsets.len() {
                return Err(FontError::FaceIndexOutOfBounds {
                    index: face_index,
                    total: ttc.face_offsets.len(),
                });
            }
            ttc.face_offsets[face_index]
        } else {
            if face_index != 0 {
                return Err(FontError::FaceIndexOutOfBounds {
                    index: face_index,
                    total: 1,
                });
            }
            0
        };

        let directory = SfntDirectory::parse_at(&backing, sfnt_offset, budget)?;
        let head = HeadTable::parse(directory.require_table(&backing, SfntTag::HEAD)?)?;
        let hhea = HheaTable::parse(directory.require_table(&backing, SfntTag::HHEA)?)?;
        let maxp = MaxpTable::parse(directory.require_table(&backing, SfntTag::MAXP)?)?;
        let hmtx = HmtxTable::parse(
            directory.require_table(&backing, SfntTag::HMTX)?,
            hhea.number_of_hmetrics,
            maxp.num_glyphs,
            head.units_per_em,
        )?;
        let cmap = GlyphMap::parse(directory.require_table(&backing, SfntTag::CMAP)?)?;

        let names = directory
            .table_slice(&backing, SfntTag::NAME)
            .and_then(|s| NameTable::parse(s).ok())
            .unwrap_or_default();
        let os2 = directory
            .table_slice(&backing, SfntTag::OS2)
            .and_then(|s| Os2Table::parse(s).ok());
        let post = directory
            .table_slice(&backing, SfntTag::POST)
            .and_then(|s| PostTable::parse(s).ok());

        let vhea = directory
            .table_slice(&backing, SfntTag::VHEA)
            .and_then(|s| VheaTable::parse(s).ok());
        let vmtx = match (&vhea, directory.table_slice(&backing, SfntTag::VMTX)) {
            (Some(vh), Some(vm_raw)) => VmtxTable::parse(
                vm_raw,
                vh.num_of_long_ver_metrics,
                maxp.num_glyphs,
                head.units_per_em,
            )
            .ok(),
            _ => None,
        };
        let vorg = directory
            .table_slice(&backing, SfntTag::VORG)
            .and_then(|s| VorgTable::parse(s).ok());
        let trak = directory
            .table_slice(&backing, SfntTag::TRAK)
            .and_then(|s| TrakTable::parse(s).ok());

        let loca = if directory.table_mask.has_truetype_outlines() {
            directory
                .table_slice(&backing, SfntTag::LOCA)
                .and_then(|s| LocaTable::parse(s, head.index_to_loc_format, maxp.num_glyphs).ok())
        } else {
            None
        };
        let cff_meta = if directory.table_mask.has(SfntTag::CFF) {
            directory
                .table_slice(&backing, SfntTag::CFF)
                .and_then(|s| CffFontMeta::parse(s).ok())
        } else {
            None
        };

        let fvar = directory
            .table_slice(&backing, SfntTag::FVAR)
            .and_then(|s| FvarTable::parse(s).ok());
        let avar = directory
            .table_slice(&backing, SfntTag::AVAR)
            .and_then(|s| AvarTable::parse(s).ok());
        let hvar = directory
            .table_slice(&backing, SfntTag::HVAR)
            .and_then(|s| HvarTable::parse(s).ok());
        let gvar = directory
            .table_slice(&backing, SfntTag::GVAR)
            .and_then(|s| GvarTable::parse(s).ok());
        let cpal = directory
            .table_slice(&backing, SfntTag::CPAL)
            .and_then(|s| CpalTable::parse(s).ok());
        let colr = directory
            .table_slice(&backing, SfntTag::COLR)
            .and_then(|s| ColrTable::parse(s).ok());
        let sbix = directory
            .table_slice(&backing, SfntTag::SBIX)
            .and_then(|s| SbixTable::parse(s).ok());

        let kern = directory
            .table_slice(&backing, SfntTag::KERN)
            .and_then(|s| KernTable::parse_with_budget(s, budget).ok());
        let kerx = directory
            .table_slice(&backing, SfntTag::KERX)
            .and_then(|s| KerxTable::parse(s, budget).ok())
            .filter(KerxTable::has_subtables);
        let morx = directory
            .table_slice(&backing, SfntTag::MORX)
            .and_then(|s| MorxTable::parse_with_budget(s, maxp.num_glyphs, budget).ok());
        let cbdt_cblc = match (
            directory.table_slice(&backing, SfntTag::CBLC),
            directory.table_slice(&backing, SfntTag::CBDT),
        ) {
            (Some(cblc_raw), Some(cbdt_raw)) => {
                CbdtCblcTable::parse(cblc_raw, cbdt_raw, budget).ok()
            }
            _ => None,
        };
        let gpos_kern = directory
            .table_slice(&backing, SfntTag::GPOS)
            .and_then(|s| GposKernTable::parse(s, budget).ok())
            .filter(GposKernTable::has_subtables);

        let head_slice = directory.require_table(&backing, SfntTag::HEAD)?;
        let mut fp = fnv1a64_fingerprint(head_slice);
        fp ^= (face_index as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        fp ^= fnv1a64_fingerprint(names.postscript_name.as_bytes());

        let axis_cnt = fvar.as_ref().map_or(0, |f| f.axes.len());

        Ok(Self {
            backing,
            face_index,
            fingerprint: fp,
            directory,
            names,
            head,
            hhea,
            maxp,
            os2,
            post,
            hmtx,
            cmap,
            vhea,
            vmtx,
            vorg,
            trak,
            loca,
            cff_meta,
            fvar,
            avar,
            hvar,
            gvar,
            cpal,
            colr,
            sbix,
            kern,
            morx,
            kerx,
            cbdt_cblc,
            gpos_kern,
            active_norm_coords_q14: vec![0i16; axis_cnt],
        })
    }

    #[inline]
    pub fn table_mask(&self) -> FontTableBitmask64 {
        self.directory.table_mask
    }

    #[inline]
    pub fn flavor(&self) -> SfntFlavor {
        self.directory.flavor
    }

    #[inline]
    pub fn raw_table(&self, tag: SfntTag) -> Option<&[u8]> {
        self.directory.table_slice(&self.backing, tag)
    }

    #[inline]
    pub fn verify_table_checksum(&self, tag: SfntTag) -> Option<bool> {
        self.directory.verify_table_checksum(&self.backing, tag)
    }

    #[inline]
    pub fn units_per_em(&self) -> u16 {
        self.head.units_per_em
    }

    #[inline]
    pub fn num_glyphs(&self) -> u16 {
        self.maxp.num_glyphs
    }

    #[inline]
    pub fn weight_class(&self) -> u16 {
        self.os2
            .as_ref()
            .map(|o| o.weight_class)
            .unwrap_or_else(|| if self.head.is_mac_bold() { 700 } else { 400 })
    }

    #[inline]
    pub fn is_italic(&self) -> bool {
        self.os2.as_ref().is_some_and(|o| o.is_italic())
            || self.head.is_mac_italic()
            || self.post.as_ref().is_some_and(|p| p.italic_angle_q16 != 0)
    }

    #[inline]
    pub fn is_bold(&self) -> bool {
        self.os2.as_ref().is_some_and(|o| o.is_bold()) || self.head.is_mac_bold()
    }

    #[inline]
    pub fn typographic_ascender(&self) -> i16 {
        if let Some(o) = &self.os2 {
            if o.use_typo_metrics() && o.typo_ascender > 0 {
                return o.typo_ascender;
            }
        }
        self.hhea.ascender
    }

    #[inline]
    pub fn typographic_descender(&self) -> i16 {
        if let Some(o) = &self.os2 {
            if o.use_typo_metrics() && o.typo_descender < 0 {
                return o.typo_descender;
            }
        }
        self.hhea.descender
    }

    #[inline]
    pub fn typographic_line_gap(&self) -> i16 {
        if let Some(o) = &self.os2 {
            if o.use_typo_metrics() {
                return o.typo_line_gap;
            }
        }
        self.hhea.line_gap
    }

    pub fn with_variation_coords(&self, user_coords: &[(SfntTag, f32)]) -> Self {
        let mut cloned = self.clone();
        cloned.set_variation_coords(user_coords);
        cloned
    }

    pub fn set_variation_coords(&mut self, user_coords: &[(SfntTag, f32)]) {
        if let Some(fv) = &self.fvar {
            self.active_norm_coords_q14 = fv.normalize_user_coords(user_coords, self.avar.as_ref());
            let mut h = self.fingerprint;
            for &c in &self.active_norm_coords_q14 {
                h ^= (c as u16 as u64).wrapping_mul(0x0100_0000_01B3);
            }
            self.fingerprint = h;
        }
    }

    #[inline]
    pub fn normalized_coords_q14(&self) -> &[i16] {
        &self.active_norm_coords_q14
    }

    #[inline]
    pub fn glyph_id(&self, ch: char) -> u16 {
        self.cmap.lookup(ch)
    }

    #[inline]
    pub fn glyph_id_with_variation(&self, base: char, selector: char) -> UvsLookup {
        self.cmap.lookup_variation(base, selector)
    }

    #[inline]
    pub fn supports_char(&self, ch: char) -> bool {
        if let Some(o) = &self.os2 {
            if !o.unicode_range.probably_supports_char(ch) && (ch as u32) >= 256 {
                return self.cmap.lookup(ch) != 0;
            }
        }
        self.cmap.lookup(ch) != 0
    }

    #[inline]
    pub fn glyph_advance_units(&self, gid: u16) -> i32 {
        let base = self.hmtx.advance_width(gid) as i32;
        if let Some(hv) = &self.hvar {
            let delta = hv.advance_width_delta(gid, &self.active_norm_coords_q14);
            return (base + delta).max(0);
        }
        if self.has_active_variation_coords() {
            if let Some(var_ctx) = self.truetype_variation_context() {
                if let (Some(loca), Some(glyf)) = (&self.loca, self.raw_table(SfntTag::GLYF)) {
                    if let Some(metrics) = compute_varied_horizontal_metrics(
                        glyf,
                        loca,
                        self.maxp.num_glyphs,
                        gid,
                        var_ctx,
                    ) {
                        return metrics.advance_width.max(0);
                    }
                }
            }
        }
        base.max(0)
    }

    /// Returns the horizontal left side bearing in design units, applying `HVAR` or `gvar` phantom deltas when varied.
    #[doc(hidden)]
    #[inline]
    pub fn glyph_lsb_units(&self, gid: u16) -> i32 {
        let base = self.hmtx.left_side_bearing(gid) as i32;
        if let Some(hv) = &self.hvar {
            return base.saturating_add(hv.lsb_delta(gid, &self.active_norm_coords_q14));
        }
        if self.has_active_variation_coords() {
            if let Some(var_ctx) = self.truetype_variation_context() {
                if let (Some(loca), Some(glyf)) = (&self.loca, self.raw_table(SfntTag::GLYF)) {
                    if let Some(metrics) = compute_varied_horizontal_metrics(
                        glyf,
                        loca,
                        self.maxp.num_glyphs,
                        gid,
                        var_ctx,
                    ) {
                        return metrics.lsb;
                    }
                }
            }
        }
        base
    }

    #[inline]
    fn has_active_variation_coords(&self) -> bool {
        !self.active_norm_coords_q14.is_empty()
            && self.active_norm_coords_q14.iter().any(|&c| c != 0)
    }

    #[inline]
    fn truetype_variation_context(&self) -> Option<TrueTypeVariationContext<'_>> {
        if !self.has_active_variation_coords() {
            return None;
        }
        let gvar = self.gvar.as_ref()?;
        let gvar_raw = self.raw_table(SfntTag::GVAR)?;
        Some(TrueTypeVariationContext {
            gvar,
            gvar_raw,
            norm_coords_q14: &self.active_norm_coords_q14,
            hmtx: &self.hmtx,
        })
    }

    #[inline]
    pub fn glyph_vertical_advance_units(&self, gid: u16) -> i32 {
        self.vmtx
            .as_ref()
            .map(|vm| vm.advance_height(gid) as i32)
            .unwrap_or(self.head.units_per_em as i32)
    }

    #[inline]
    pub fn glyph_vert_origin_y_units(&self, gid: u16) -> i32 {
        if let Some(vo) = &self.vorg {
            return vo.vert_origin_y(gid) as i32;
        }
        self.typographic_ascender() as i32
    }

    #[inline]
    pub fn design_units_to_q26(&self, units: i32, font_size: Q26Pt) -> Q26Pt {
        let upem = (self.head.units_per_em.max(1)) as i64;
        let num = (units as i64) * (font_size.0 as i64);
        let q = if num >= 0 {
            (num + upem / 2) / upem
        } else {
            (num - upem / 2) / upem
        };
        Q26Pt(q.clamp(i32::MIN as i64, i32::MAX as i64) as i32)
    }

    #[inline]
    pub fn glyph_advance_q26(&self, gid: u16, font_size: Q26Pt) -> Q26Pt {
        self.design_units_to_q26(self.glyph_advance_units(gid), font_size)
    }

    #[inline]
    pub fn char_advance_q26(&self, ch: char, font_size: Q26Pt) -> Q26Pt {
        self.glyph_advance_q26(self.glyph_id(ch), font_size)
    }

    #[inline]
    pub fn baseline_offset_q26(&self, font_size: Q26Pt) -> Q26Pt {
        let asc = self.typographic_ascender().max(1) as i32;
        self.design_units_to_q26(asc, font_size)
    }

    #[inline]
    pub fn natural_line_height_q26(&self, font_size: Q26Pt, multiplier_x64: i32) -> Q26Pt {
        let span = (self.typographic_ascender() as i32) - (self.typographic_descender() as i32)
            + (self.typographic_line_gap() as i32);
        let base = self
            .design_units_to_q26(span.max(1), font_size)
            .0
            .max(font_size.0);
        Q26Pt(((base * multiplier_x64) + 32) >> 6)
    }

    #[inline]
    pub fn pair_kerning_units(&self, left_gid: u16, right_gid: u16) -> i16 {
        if let (Some(gpos_kern), Some(gpos_raw)) = (&self.gpos_kern, self.raw_table(SfntTag::GPOS))
        {
            return gpos_kern.horizontal_kerning(gpos_raw, left_gid, right_gid);
        }
        self.legacy_pair_kerning_units(left_gid, right_gid)
    }

    /// Queries horizontal kerning scoped to an OpenType `ScriptTag` and optional `LangSysTag`,
    /// falling back to AAT `kerx`/`kern` when no `GPOS` kerning table is present.
    #[doc(hidden)]
    #[inline]
    pub fn pair_kerning_units_for_script(
        &self,
        script_tag: SfntTag,
        lang_tag: Option<SfntTag>,
        left_gid: u16,
        right_gid: u16,
    ) -> i16 {
        if let (Some(gpos_kern), Some(gpos_raw)) = (&self.gpos_kern, self.raw_table(SfntTag::GPOS))
        {
            return gpos_kern.horizontal_kerning_for_script(
                gpos_raw, script_tag, lang_tag, left_gid, right_gid,
            );
        }
        self.legacy_pair_kerning_units(left_gid, right_gid)
    }

    /// Queries horizontal kerning exclusively from AAT `kerx` or legacy `kern` tables.
    #[doc(hidden)]
    #[inline]
    pub fn legacy_pair_kerning_units(&self, left_gid: u16, right_gid: u16) -> i16 {
        if let Some(kx) = &self.kerx {
            let v = kx.horizontal_kerning(left_gid, right_gid);
            if v != 0 || self.kern.is_none() {
                return v;
            }
        }
        self.kern
            .as_ref()
            .map(|k| k.horizontal_kerning(left_gid, right_gid))
            .unwrap_or(0)
    }

    /// Applies AAT `kerx` (preferred) or legacy `kern` (including Format 1 state tables) across a glyph slice.
    #[doc(hidden)]
    pub fn apply_aat_kerning_slice(&self, gids: &[u16], adjustments: &mut [i32]) -> bool {
        if let Some(kx) = &self.kerx {
            kx.apply_horizontal_kerning_slice(gids, adjustments);
            return true;
        }
        if let Some(k) = &self.kern {
            k.apply_horizontal_kerning_slice(gids, adjustments);
            return true;
        }
        false
    }

    /// Returns the cached `GPOS` `kern` PairPos table when present.
    #[doc(hidden)]
    #[inline]
    pub fn gpos_kern_table(&self) -> Option<&GposKernTable> {
        self.gpos_kern.as_ref()
    }

    /// Returns the parsed AAT `kerx` extended kerning table when present.
    #[doc(hidden)]
    #[inline]
    pub fn kerx_table(&self) -> Option<&KerxTable> {
        self.kerx.as_ref()
    }

    /// Returns `true` when this face provides cached OpenType `GPOS` `kern` PairPos lookups.
    #[doc(hidden)]
    #[inline]
    pub fn has_gpos_kerning(&self) -> bool {
        self.gpos_kern.is_some()
    }

    /// Returns CoreText-compatible vertical line metrics from `hhea` and `OS/2`.
    #[doc(hidden)]
    #[inline]
    pub fn coretext_vertical_metrics(&self) -> CoreTextVerticalMetrics {
        let (typo_ascender, typo_descender, typo_line_gap, use_typo_metrics) = match &self.os2 {
            Some(o) => (
                Some(o.typo_ascender),
                Some(o.typo_descender),
                Some(o.typo_line_gap),
                o.use_typo_metrics(),
            ),
            None => (None, None, None, false),
        };
        CoreTextVerticalMetrics {
            units_per_em: self.head.units_per_em,
            hhea_ascender: self.hhea.ascender,
            hhea_descender: self.hhea.descender,
            hhea_line_gap: self.hhea.line_gap,
            typo_ascender,
            typo_descender,
            typo_line_gap,
            use_typo_metrics,
            effective_ascender: self.typographic_ascender(),
            effective_descender: self.typographic_descender(),
            effective_line_gap: self.typographic_line_gap(),
        }
    }

    /// Returns vertical line metrics strictly sourced from the `hhea` table (`ascender`, `descender`,
    /// `lineGap`) without `OS/2` `sTypo*` override, for incremental CoreText metric alignment.
    #[doc(hidden)]
    #[inline]
    pub fn hhea_vertical_metrics(&self) -> CoreTextVerticalMetrics {
        let (typo_ascender, typo_descender, typo_line_gap) = match &self.os2 {
            Some(o) => (
                Some(o.typo_ascender),
                Some(o.typo_descender),
                Some(o.typo_line_gap),
            ),
            None => (None, None, None),
        };
        CoreTextVerticalMetrics {
            units_per_em: self.head.units_per_em,
            hhea_ascender: self.hhea.ascender,
            hhea_descender: self.hhea.descender,
            hhea_line_gap: self.hhea.line_gap,
            typo_ascender,
            typo_descender,
            typo_line_gap,
            use_typo_metrics: false,
            effective_ascender: self.hhea.ascender,
            effective_descender: self.hhea.descender,
            effective_line_gap: self.hhea.line_gap,
        }
    }

    /// Computes exact `hmtx`-based advance and vertical metrics for an `sbix` or color glyph.
    #[doc(hidden)]
    #[inline]
    pub fn color_glyph_metrics_q26(&self, gid: u16, font_size: Q26Pt) -> ColorGlyphMetricsQ26 {
        let raw_adv = self.glyph_advance_units(gid);
        let eff_adv_units = if raw_adv > 0 {
            raw_adv
        } else if self.sbix.is_some() && gid != 0 {
            self.head.units_per_em as i32
        } else {
            0
        };
        let lsb_units = self.hmtx.left_side_bearing(gid) as i32;
        let asc_units = self.hhea.ascender.max(1) as i32;
        let desc_units = (-self.hhea.descender).max(0) as i32;
        let span_units = ((self.hhea.ascender as i32) - (self.hhea.descender as i32)
            + (self.hhea.line_gap as i32))
            .max(1);
        ColorGlyphMetricsQ26 {
            x_advance: self.design_units_to_q26(eff_adv_units, font_size),
            lsb: self.design_units_to_q26(lsb_units, font_size),
            ascent: self.design_units_to_q26(asc_units, font_size),
            descent: self.design_units_to_q26(desc_units, font_size),
            line_height: self.design_units_to_q26(span_units, font_size),
            is_sbix: self.sbix.is_some(),
        }
    }

    /// Computes the true `hmtx` horizontal advance for an `sbix` or color glyph in `Q26Pt`.
    #[doc(hidden)]
    #[inline]
    pub fn color_glyph_advance_q26(&self, gid: u16, font_size: Q26Pt) -> Q26Pt {
        self.color_glyph_metrics_q26(gid, font_size).x_advance
    }

    pub fn extract_design_outline(&self, glyph_id: u16) -> Result<DesignGlyphOutline, FontError> {
        self.extract_design_outline_inner(glyph_id, None)
    }

    /// Extracts a design-unit glyph outline while enforcing `SecurityBudget` point/contour limits.
    #[doc(hidden)]
    pub fn extract_design_outline_with_budget(
        &self,
        glyph_id: u16,
        budget: &SecurityBudget,
    ) -> Result<DesignGlyphOutline, FontError> {
        self.extract_design_outline_inner(glyph_id, Some(budget))
    }

    fn extract_design_outline_inner(
        &self,
        glyph_id: u16,
        budget: Option<&SecurityBudget>,
    ) -> Result<DesignGlyphOutline, FontError> {
        if let (Some(loca), Some(glyf)) = (&self.loca, self.raw_table(SfntTag::GLYF)) {
            let var_ctx = self.truetype_variation_context();
            return decode_truetype_glyph_varied(
                glyf,
                loca,
                self.maxp.num_glyphs,
                glyph_id,
                var_ctx,
                budget,
            );
        }
        if let (Some(cff_meta), Some(cff_raw)) = (&self.cff_meta, self.raw_table(SfntTag::CFF)) {
            return cff_meta.decode_glyph_outline_for_upem(
                cff_raw,
                glyph_id,
                self.head.units_per_em,
            );
        }
        Ok(DesignGlyphOutline::empty(glyph_id))
    }

    pub fn extract_colored_outline_layers(
        &self,
        glyph_id: u16,
        palette_index: usize,
        foreground_rgba: [u8; 4],
        font_size: Q26Pt,
        origin: PointQ26,
    ) -> Result<Option<Vec<ColoredOutlineLayer>>, FontError> {
        let (Some(colr), Some(cpal)) = (&self.colr, &self.cpal) else {
            return Ok(None);
        };
        let Some(records) = colr.layers_for_glyph(glyph_id) else {
            return Ok(None);
        };
        let mut layers = Vec::with_capacity(records.len());
        for rec in records {
            let rgba = cpal.resolve_color(palette_index, rec.palette_entry_index, foreground_rgba);
            let outline =
                self.extract_scaled_outline(rec.layer_glyph_id, font_size, origin, false)?;
            layers.push(ColoredOutlineLayer {
                layer_glyph_id: rec.layer_glyph_id,
                rgba,
                outline,
            });
        }
        Ok(Some(layers))
    }

    pub fn extract_scaled_outline(
        &self,
        glyph_id: u16,
        font_size: Q26Pt,
        origin: PointQ26,
        synthetic_italic: bool,
    ) -> Result<GlyphOutline, FontError> {
        self.extract_scaled_outline_xy(glyph_id, font_size, font_size, origin, synthetic_italic)
    }

    /// Extracts a glyph outline scaled with independent horizontal and vertical em sizes.
    #[doc(hidden)]
    pub fn extract_scaled_outline_xy(
        &self,
        glyph_id: u16,
        font_size_x: Q26Pt,
        font_size_y: Q26Pt,
        origin: PointQ26,
        synthetic_italic: bool,
    ) -> Result<GlyphOutline, FontError> {
        let design = self.extract_design_outline(glyph_id)?;
        let shear_q16 = if synthetic_italic && !self.is_italic() {
            13_926
        } else {
            0
        };
        Ok(design.scale_to_page_q26_xy(
            self.head.units_per_em,
            font_size_x,
            font_size_y,
            origin,
            shear_q16,
        ))
    }

    pub fn extract_sbix_bitmap(
        &self,
        glyph_id: u16,
        target_ppem: u16,
    ) -> Option<SbixGlyphBitmap<'_>> {
        let sbix = self.sbix.as_ref()?;
        let raw = self.raw_table(SfntTag::SBIX)?;
        sbix.glyph_bitmap(raw, self.maxp.num_glyphs, glyph_id, target_ppem)
    }

    /// Extracts `sbix` strike metadata including `origin_offset_x`, `origin_offset_y`, `ppem`,
    /// `ppi`, and classified graphic type (`png `, `jpg `, `tiff`, etc.).
    #[doc(hidden)]
    pub fn extract_sbix_strike_metadata(
        &self,
        glyph_id: u16,
        target_ppem: u16,
    ) -> Option<SbixStrikeGlyphMeta<'_>> {
        let sbix = self.sbix.as_ref()?;
        let raw = self.raw_table(SfntTag::SBIX)?;
        sbix.glyph_strike_metadata(raw, self.maxp.num_glyphs, glyph_id, target_ppem)
    }

    /// Returns `true` when this face contains validated OpenType `CBDT`/`CBLC` bitmap strikes.
    #[doc(hidden)]
    #[inline]
    pub fn has_cbdt_bitmaps(&self) -> bool {
        self.cbdt_cblc.is_some()
    }

    /// Extracts a `CBDT`/`CBLC` PNG color bitmap glyph (formats 17/18/19) under `SecurityBudget`.
    #[doc(hidden)]
    pub fn extract_cbdt_bitmap(
        &self,
        glyph_id: u16,
        target_ppem: u16,
        budget: &SecurityBudget,
    ) -> Result<Option<CbdtGlyphBitmap<'_>>, FontError> {
        let (Some(table), Some(cblc_raw), Some(cbdt_raw)) = (
            &self.cbdt_cblc,
            self.raw_table(SfntTag::CBLC),
            self.raw_table(SfntTag::CBDT),
        ) else {
            return Ok(None);
        };
        table.extract_png_glyph(cblc_raw, cbdt_raw, glyph_id, target_ppem, budget)
    }

    #[inline]
    pub fn has_color_glyph(&self, glyph_id: u16) -> bool {
        if let (Some(colr), Some(_)) = (&self.colr, &self.cpal) {
            if colr.layers_for_glyph(glyph_id).is_some() {
                return true;
            }
        }
        if self.sbix.is_some() && self.extract_sbix_bitmap(glyph_id, 64).is_some() {
            return true;
        }
        if self.cbdt_cblc.is_some() {
            let budget = SecurityBudget::strict_default();
            if self
                .extract_cbdt_bitmap(glyph_id, 109, &budget)
                .ok()
                .flatten()
                .is_some()
            {
                return true;
            }
        }
        false
    }

    /// Returns `true` when the font's `fvar` table defines `axis_tag` (e.g. `wght`, `opsz`).
    #[doc(hidden)]
    #[inline]
    pub fn has_variation_axis(&self, axis_tag: SfntTag) -> bool {
        self.fvar
            .as_ref()
            .is_some_and(|fv| fv.axes.iter().any(|a| a.tag == axis_tag))
    }

    pub fn with_weight_variation(&self, target_weight: f32) -> Option<Self> {
        let fv = self.fvar.as_ref()?;
        let wght_tag = SfntTag::from_bytes(*b"wght");
        if !fv.axes.iter().any(|a| a.tag == wght_tag) {
            return None;
        }
        Some(self.with_variation_coords(&[(wght_tag, target_weight)]))
    }

    /// Returns a cloned face instantiated at `optical_size_pt` along the `opsz` axis when present.
    #[doc(hidden)]
    pub fn with_optical_size_variation(&self, optical_size_pt: f32) -> Option<Self> {
        if !optical_size_pt.is_finite() || optical_size_pt <= 0.0 {
            return None;
        }
        let fv = self.fvar.as_ref()?;
        let opsz_tag = SfntTag::from_bytes(*b"opsz");
        if !fv.axes.iter().any(|a| a.tag == opsz_tag) {
            return None;
        }
        Some(self.with_variation_coords(&[(opsz_tag, optical_size_pt)]))
    }

    /// Returns a cloned face instantiated simultaneously along `wght` and `opsz` axes when either exists.
    #[doc(hidden)]
    pub fn with_weight_and_optical_size(
        &self,
        target_weight: f32,
        optical_size_pt: f32,
    ) -> Option<Self> {
        let fv = self.fvar.as_ref()?;
        let wght_tag = SfntTag::from_bytes(*b"wght");
        let opsz_tag = SfntTag::from_bytes(*b"opsz");
        let has_wght = fv.axes.iter().any(|a| a.tag == wght_tag) && target_weight.is_finite();
        let has_opsz = fv.axes.iter().any(|a| a.tag == opsz_tag)
            && optical_size_pt.is_finite()
            && optical_size_pt > 0.0;
        if !has_wght && !has_opsz {
            return None;
        }
        let mut coords = Vec::with_capacity(2);
        if has_wght {
            coords.push((wght_tag, target_weight));
        }
        if has_opsz {
            coords.push((opsz_tag, optical_size_pt));
        }
        Some(self.with_variation_coords(&coords))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FallbackScriptGroup {
    Latin,
    KoreanHangul,
    CjkIdeograph,
    JapaneseKana,
    Arabic,
    Hebrew,
    CyrillicGreek,
    IndicThai,
    SymbolsEmoji,
}

impl FallbackScriptGroup {
    pub const fn classify_char(ch: char) -> Self {
        let u = ch as u32;
        match u {
            0xAC00..=0xD7AF
            | 0x1100..=0x11FF
            | 0x3130..=0x318F
            | 0xA960..=0xA97F
            | 0xD7B0..=0xD7FF => Self::KoreanHangul,
            0x3040..=0x30FF | 0x31F0..=0x31FF => Self::JapaneseKana,
            0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2CEAF => {
                Self::CjkIdeograph
            }
            0x0600..=0x06FF
            | 0x0750..=0x077F
            | 0x08A0..=0x08FF
            | 0xFB50..=0xFDFF
            | 0xFE70..=0xFEFF => Self::Arabic,
            0x0590..=0x05FF | 0xFB1D..=0xFB4F => Self::Hebrew,
            0x0370..=0x052F => Self::CyrillicGreek,
            0x0900..=0x0E7F => Self::IndicThai,
            0x2000..=0x2BFF | 0x1F000..=0x1FAFF => Self::SymbolsEmoji,
            _ => Self::Latin,
        }
    }
}

#[derive(Debug, Clone, Default)]
struct FontRegistryInner {
    faces: Vec<FontFace>,
    face_canon_names: Vec<(String, String)>,
    alias_to_face: BTreeMap<String, usize>,
    fallback_order: Vec<usize>,
}

#[derive(Debug, Clone, Default)]
pub struct FontRegistry {
    inner: Arc<FontRegistryInner>,
    system_emoji_enabled: bool,
}

impl FontRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    #[doc(hidden)]
    pub const fn allows_system_emoji(&self) -> bool {
        self.system_emoji_enabled
    }

    pub fn shared_system_defaults() -> Arc<Self> {
        Arc::clone(SHARED_SYSTEM_REGISTRY.get_or_init(|| {
            let budget = SecurityBudget::strict_default();
            Arc::new(Self::with_system_defaults(&budget))
        }))
    }

    pub fn shared_emoji_face() -> Option<&'static FontFace> {
        SHARED_EMOJI_FACE
            .get_or_init(|| {
                let budget = SecurityBudget::strict_default();
                if let Ok(dir) = std::env::var("PGX2_FONT_DIR") {
                    if let Ok(rd) = fs::read_dir(&dir) {
                        for entry in rd.flatten() {
                            let p = entry.path();
                            let name = p
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or("")
                                .to_ascii_lowercase();
                            if name.contains("emoji")
                                && (name.ends_with(".ttf")
                                    || name.ends_with(".ttc")
                                    || name.ends_with(".otf"))
                            {
                                if let Ok(face) = FontFace::load_path(&p, 0, &budget) {
                                    return Some(face);
                                }
                            }
                        }
                    }
                }
                let emoji_candidates = [
                    "/System/Library/Fonts/Apple Color Emoji.ttc",
                    "/usr/share/fonts/truetype/noto/NotoColorEmoji.ttf",
                    "/usr/share/fonts/noto-emoji/NotoColorEmoji.ttf",
                    "C:\\Windows\\Fonts\\seguiemj.ttf",
                ];
                for path_str in emoji_candidates {
                    let p = Path::new(path_str);
                    if !p.exists() {
                        continue;
                    }
                    if let Ok(face) = FontFace::load_path(p, 0, &budget) {
                        return Some(face);
                    }
                }
                None
            })
            .as_ref()
    }

    pub fn load_font_dir(&mut self, dir: &Path, budget: &SecurityBudget) -> usize {
        let before = self.inner.faces.len();
        let loaded = self.load_font_dir_raw(dir, budget);
        if self.inner.faces.len() > before {
            self.register_fallback_style_aliases(before);
        }
        loaded
    }

    fn load_font_dir_raw(&mut self, dir: &Path, budget: &SecurityBudget) -> usize {
        if budget.validate().is_err() {
            return 0;
        }
        let mut loaded = 0usize;
        let Ok(rd) = fs::read_dir(dir) else {
            return 0;
        };
        let mut paths: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                matches!(
                    p.extension()
                        .and_then(|s| s.to_str())
                        .map(|s| s.to_ascii_lowercase())
                        .as_deref(),
                    Some("ttf" | "otf" | "ttc")
                )
            })
            .collect();
        paths.sort();
        for p in paths {
            if let Ok(bytes) = fs::read(&p) {
                if let Ok(ids) = self.register_font_collection_bytes(bytes, budget) {
                    loaded += ids.len();
                }
            }
        }
        loaded
    }

    pub fn with_system_defaults(budget: &SecurityBudget) -> Self {
        if budget.validate().is_err() {
            return Self::new();
        }
        let mut reg = Self::new();
        let no_system_fonts = std::env::var("PGX2_NO_SYSTEM_FONTS")
            .ok()
            .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
        reg.system_emoji_enabled = !no_system_fonts;
        let mut env_dir_loaded = false;
        if let Ok(font_dir) = std::env::var("PGX2_FONT_DIR") {
            let dir_path = Path::new(&font_dir);
            if dir_path.is_dir() && reg.load_font_dir_raw(dir_path, budget) > 0 {
                env_dir_loaded = true;
            }
        }
        if no_system_fonts {
            reg.load_bundled_fallback_fonts(budget);
            if env_dir_loaded {
                reg.register_fallback_style_aliases(0);
            }
            return reg;
        }
        let candidates: &[(&str, &[&str])] = &[
            (
                "/System/Library/Fonts/HelveticaNeue.ttc",
                &[
                    "HelveticaNeue",
                    "HelveticaNeue-Bold",
                    "HelveticaNeue-Italic",
                    "HelveticaNeue-BoldItalic",
                    "HelveticaNeue-Medium",
                    "HelveticaNeue-MediumItalic",
                    "HelveticaNeue-Light",
                    "HelveticaNeue-LightItalic",
                    "HelveticaNeue-Thin",
                    "HelveticaNeue-ThinItalic",
                ],
            ),
            (
                "/System/Library/Fonts/Helvetica.ttc",
                &[
                    "Helvetica",
                    "Helvetica-Bold",
                    "Helvetica-Oblique",
                    "Helvetica-BoldOblique",
                ],
            ),
            (
                "/System/Library/Fonts/LucidaGrande.ttc",
                &["LucidaGrande", "LucidaGrande-Bold"],
            ),
            (
                "/System/Library/Fonts/AppleSDGothicNeo.ttc",
                &[
                    "AppleSDGothicNeo-Regular",
                    "AppleSDGothicNeo-Bold",
                    "AppleSDGothicNeo-Medium",
                    "AppleSDGothicNeo-Light",
                    "AppleSDGothicNeo-SemiBold",
                ],
            ),
            (
                "/System/Library/Fonts/PingFang.ttc",
                &[
                    "PingFangSC-Regular",
                    "PingFangSC-Semibold",
                    "PingFangTC-Regular",
                    "PingFangHK-Regular",
                ],
            ),
            (
                "/System/Library/Fonts/Supplemental/PingFang.ttc",
                &[
                    "PingFangSC-Regular",
                    "PingFangSC-Semibold",
                    "PingFangTC-Regular",
                ],
            ),
            (
                "/System/Library/Fonts/Hiragino Sans GB.ttc",
                &["HiraginoSansGB-W3", "HiraginoSansGB-W6"],
            ),
            (
                "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc",
                &["HiraginoSans-W3"],
            ),
            (
                "/System/Library/Fonts/ヒラギノ角ゴシック W6.ttc",
                &["HiraginoSans-W6"],
            ),
            (
                "/System/Library/Fonts/ヒラギノ明朝 ProN.ttc",
                &["HiraMinProN-W3", "HiraMinProN-W6"],
            ),
            (
                "/System/Library/Fonts/STHeiti Light.ttc",
                &["STHeitiSC-Light", "STHeitiTC-Light"],
            ),
            (
                "/System/Library/Fonts/STHeiti Medium.ttc",
                &["STHeitiSC-Medium", "STHeitiTC-Medium"],
            ),
            (
                "/System/Library/Fonts/Supplemental/Songti.ttc",
                &[
                    "STSongti-SC-Regular",
                    "STSongti-SC-Bold",
                    "STSongti-TC-Regular",
                ],
            ),
            (
                "/System/Library/Fonts/Supplemental/AppleMyungjo.ttf",
                &["AppleMyungjo"],
            ),
            ("/System/Library/Fonts/NewYork.ttf", &["NewYork-Regular"]),
            (
                "/System/Library/Fonts/NewYorkItalic.ttf",
                &["NewYork-RegularItalic"],
            ),
            (
                "/System/Library/Fonts/Supplemental/Times New Roman.ttf",
                &["TimesNewRomanPSMT"],
            ),
            (
                "/System/Library/Fonts/Supplemental/Times New Roman Bold.ttf",
                &["TimesNewRomanPS-BoldMT"],
            ),
            (
                "/System/Library/Fonts/Supplemental/Times New Roman Italic.ttf",
                &["TimesNewRomanPS-ItalicMT"],
            ),
            (
                "/System/Library/Fonts/Supplemental/Times New Roman Bold Italic.ttf",
                &["TimesNewRomanPS-BoldItalicMT"],
            ),
            (
                "/System/Library/Fonts/Times.ttc",
                &[
                    "Times-Roman",
                    "Times-Bold",
                    "Times-Italic",
                    "Times-BoldItalic",
                ],
            ),
            (
                "/System/Library/Fonts/Menlo.ttc",
                &[
                    "Menlo-Regular",
                    "Menlo-Bold",
                    "Menlo-Italic",
                    "Menlo-BoldItalic",
                ],
            ),
            (
                "/System/Library/Fonts/Courier.ttc",
                &[
                    "Courier",
                    "Courier-Bold",
                    "Courier-Oblique",
                    "Courier-BoldOblique",
                ],
            ),
            (
                "/System/Library/Fonts/Supplemental/Courier New.ttf",
                &["CourierNewPSMT"],
            ),
            (
                "/System/Library/Fonts/Supplemental/Courier New Bold.ttf",
                &["CourierNewPS-BoldMT"],
            ),
            (
                "/System/Library/Fonts/Supplemental/Courier New Italic.ttf",
                &["CourierNewPS-ItalicMT"],
            ),
            (
                "/System/Library/Fonts/Supplemental/Courier New Bold Italic.ttf",
                &["CourierNewPS-BoldItalicMT"],
            ),
            ("/System/Library/Fonts/Supplemental/Arial.ttf", &["ArialMT"]),
            (
                "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
                &["Arial-BoldMT"],
            ),
            (
                "/System/Library/Fonts/Supplemental/Arial Italic.ttf",
                &["Arial-ItalicMT"],
            ),
            (
                "/System/Library/Fonts/Supplemental/Arial Bold Italic.ttf",
                &["Arial-BoldItalicMT"],
            ),
            (
                "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
                &["ArialUnicodeMS"],
            ),
            (
                "/System/Library/Fonts/Supplemental/Georgia.ttf",
                &["Georgia"],
            ),
            (
                "/System/Library/Fonts/Supplemental/Georgia Bold.ttf",
                &["Georgia-Bold"],
            ),
            (
                "/System/Library/Fonts/Supplemental/Georgia Italic.ttf",
                &["Georgia-Italic"],
            ),
            (
                "/System/Library/Fonts/Supplemental/Georgia Bold Italic.ttf",
                &["Georgia-BoldItalic"],
            ),
            (
                "/System/Library/Fonts/Supplemental/GillSans.ttc",
                &[
                    "GillSans",
                    "GillSans-Bold",
                    "GillSans-Italic",
                    "GillSans-BoldItalic",
                    "GillSans-SemiBold",
                    "GillSans-Light",
                ],
            ),
            (
                "/System/Library/Fonts/Palatino.ttc",
                &[
                    "Palatino-Roman",
                    "Palatino-Bold",
                    "Palatino-Italic",
                    "Palatino-BoldItalic",
                ],
            ),
            (
                "/System/Library/Fonts/Avenir.ttc",
                &[
                    "Avenir-Book",
                    "Avenir-Roman",
                    "Avenir-Medium",
                    "Avenir-Heavy",
                    "Avenir-Light",
                    "Avenir-Oblique",
                    "Avenir-MediumOblique",
                    "Avenir-HeavyOblique",
                ],
            ),
            (
                "/System/Library/Fonts/Avenir Next.ttc",
                &[
                    "AvenirNext-Regular",
                    "AvenirNext-Bold",
                    "AvenirNext-Italic",
                    "AvenirNext-BoldItalic",
                    "AvenirNext-Medium",
                    "AvenirNext-DemiBold",
                ],
            ),
            (
                "/System/Library/Fonts/Optima.ttc",
                &[
                    "Optima-Regular",
                    "Optima-Bold",
                    "Optima-Italic",
                    "Optima-BoldItalic",
                ],
            ),
            (
                "/System/Library/Fonts/Supplemental/Baskerville.ttc",
                &[
                    "Baskerville",
                    "Baskerville-Bold",
                    "Baskerville-Italic",
                    "Baskerville-BoldItalic",
                    "Baskerville-SemiBold",
                ],
            ),
            (
                "/System/Library/Fonts/Supplemental/Futura.ttc",
                &["Futura-Medium", "Futura-Bold", "Futura-MediumItalic"],
            ),
            (
                "/System/Library/Fonts/Supplemental/Verdana.ttf",
                &["Verdana"],
            ),
            (
                "/System/Library/Fonts/Supplemental/Verdana Bold.ttf",
                &["Verdana-Bold"],
            ),
            (
                "/System/Library/Fonts/Supplemental/Verdana Italic.ttf",
                &["Verdana-Italic"],
            ),
            (
                "/System/Library/Fonts/Supplemental/Verdana Bold Italic.ttf",
                &["Verdana-BoldItalic"],
            ),
            ("/System/Library/Fonts/Apple Symbols.ttf", &["AppleSymbols"]),
            ("/System/Library/Fonts/SFNS.ttf", &["SFNS"]),
            ("/System/Library/Fonts/SFNSItalic.ttf", &["SFNSItalic"]),
            ("/System/Library/Fonts/SFNSMono.ttf", &["SFNSMono"]),
            (
                "/System/Library/Fonts/GeezaPro.ttc",
                &["GeezaPro", "GeezaPro-Bold"],
            ),
            (
                "/System/Library/Fonts/Supplemental/Damascus.ttc",
                &["Damascus", "DamascusBold"],
            ),
            (
                "/System/Library/Fonts/ArialHB.ttc",
                &["ArialHebrew", "ArialHebrew-Bold"],
            ),
            ("/System/Library/Fonts/SFHebrew.ttf", &["SFHebrew"]),
            ("/System/Library/Fonts/SFArabic.ttf", &["SFArabic"]),
            (
                "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
                &["LiberationSans"],
            ),
            (
                "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
                &["LiberationSans-Bold"],
            ),
            (
                "/usr/share/fonts/truetype/liberation/LiberationSans-Italic.ttf",
                &["LiberationSans-Italic"],
            ),
            (
                "/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf",
                &["LiberationSerif"],
            ),
            (
                "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf",
                &["LiberationMono"],
            ),
            (
                "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
                &["KR"],
            ),
            (
                "/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc",
                &["KR"],
            ),
            (
                "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
                &["KR"],
            ),
            (
                "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
                &["DejaVuSans"],
            ),
            (
                "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
                &["DejaVuSans-Bold"],
            ),
            ("C:\\Windows\\Fonts\\arial.ttf", &["ArialMT", "Arial"]),
            (
                "C:\\Windows\\Fonts\\arialbd.ttf",
                &["Arial-BoldMT", "Arial"],
            ),
            ("C:\\Windows\\Fonts\\segoeui.ttf", &["SegoeUI"]),
            (
                "C:\\Windows\\Fonts\\times.ttf",
                &["TimesNewRomanPSMT", "Times"],
            ),
            ("C:\\Windows\\Fonts\\consola.ttf", &["Consolas"]),
            (
                "C:\\Windows\\Fonts\\cour.ttf",
                &["CourierNewPSMT", "Courier"],
            ),
            (
                "C:\\Windows\\Fonts\\courbd.ttf",
                &["CourierNewPS-BoldMT", "Courier"],
            ),
            (
                "C:\\Windows\\Fonts\\malgun.ttf",
                &["MalgunGothic", "Malgun"],
            ),
            (
                "C:\\Windows\\Fonts\\malgunbd.ttf",
                &["MalgunGothicBold", "Malgun"],
            ),
            ("C:\\Windows\\Fonts\\msyh.ttc", &["MicrosoftYaHei"]),
        ];

        let mut seen_paths: HashSet<PathBuf> = HashSet::new();
        for &(path_str, queries) in candidates {
            let p = Path::new(path_str);
            if !p.exists() {
                continue;
            }
            if let Ok(meta) = fs::metadata(p) {
                let len = meta.len() as usize;
                if budget.check_entry_bytes(len).is_err() {
                    continue;
                }
            }
            let canon = fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
            if !seen_paths.insert(canon) {
                continue;
            }
            if let Ok(bytes) = fs::read(p).map(Arc::new) {
                for &q in queries {
                    if let Ok(face) = FontFace::from_arc_matching(Arc::clone(&bytes), q, budget) {
                        if let Some(var_bold) = face.with_weight_variation(700.0) {
                            let fam_canon = canonical_font_key(face.names.effective_family());
                            let ps_canon = canonical_font_key(&face.names.postscript_name);
                            let id_reg = reg.register_face(face);
                            let id_bld = reg.register_face(var_bold);
                            if ps_canon.contains("sfns") || fam_canon.contains("systemfont") {
                                reg.add_alias("sfnsbold", id_bld);
                            }
                            if !fam_canon.is_empty() {
                                reg.add_alias(&format!("{}bold", fam_canon), id_bld);
                            }
                            let _ = id_reg;
                        } else {
                            reg.register_face(face);
                        }
                    }
                }
            }
        }
        reg.scan_macos_user_font_dirs(budget, &mut seen_paths);
        reg.load_bundled_fallback_fonts(budget);
        if env_dir_loaded {
            reg.register_fallback_style_aliases(0);
        }
        reg
    }

    fn scan_macos_user_font_dirs(
        &mut self,
        budget: &SecurityBudget,
        seen_paths: &mut HashSet<PathBuf>,
    ) {
        let mut user_dirs: Vec<PathBuf> = Vec::with_capacity(2);
        let sys_lib = PathBuf::from("/Library/Fonts");
        if sys_lib.is_dir() {
            user_dirs.push(sys_lib);
        }
        if let Some(home) = std::env::var_os("HOME") {
            let home_fonts = PathBuf::from(home).join("Library").join("Fonts");
            if home_fonts.is_dir() {
                user_dirs.push(home_fonts);
            }
        }
        let max_total = budget.max_total_bytes().min(MAX_USER_FONT_DIR_TOTAL_BYTES);
        let mut files_loaded = 0usize;
        let mut bytes_loaded = 0usize;
        for dir in user_dirs {
            if files_loaded >= MAX_USER_FONT_DIR_FILES || bytes_loaded >= max_total {
                break;
            }
            let (f_inc, b_inc) = self.scan_font_dir_bounded_inner(
                &dir,
                budget,
                MAX_USER_FONT_DIR_FILES - files_loaded,
                max_total - bytes_loaded,
                seen_paths,
            );
            files_loaded = files_loaded.saturating_add(f_inc);
            bytes_loaded = bytes_loaded.saturating_add(b_inc);
        }
    }

    /// Loads fonts from `dir` under explicit file-count, per-file byte, and total byte caps.
    #[doc(hidden)]
    pub fn load_font_dir_bounded(
        &mut self,
        dir: &Path,
        budget: &SecurityBudget,
        max_files: usize,
        max_total_bytes: usize,
    ) -> usize {
        if budget.validate().is_err() || max_files == 0 || max_total_bytes == 0 {
            return 0;
        }
        let before = self.inner.faces.len();
        let mut seen = HashSet::new();
        let cap_bytes = budget.max_total_bytes().min(max_total_bytes);
        let _ = self.scan_font_dir_bounded_inner(dir, budget, max_files, cap_bytes, &mut seen);
        let after = self.inner.faces.len();
        if after > before {
            self.register_fallback_style_aliases(before);
        }
        after.saturating_sub(before)
    }

    fn scan_font_dir_bounded_inner(
        &mut self,
        dir: &Path,
        budget: &SecurityBudget,
        max_files: usize,
        max_total_bytes: usize,
        seen_paths: &mut HashSet<PathBuf>,
    ) -> (usize, usize) {
        let Ok(rd) = fs::read_dir(dir) else {
            return (0, 0);
        };
        let mut paths: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                matches!(
                    p.extension()
                        .and_then(|s| s.to_str())
                        .map(|s| s.to_ascii_lowercase())
                        .as_deref(),
                    Some("ttf" | "otf" | "ttc")
                )
            })
            .collect();
        paths.sort();

        let max_file_bytes = budget.max_entry_bytes().min(MAX_USER_FONT_FILE_BYTES);
        let mut files_used = 0usize;
        let mut bytes_used = 0usize;

        for p in paths {
            if files_used >= max_files || bytes_used >= max_total_bytes {
                break;
            }
            let Ok(meta) = fs::metadata(&p) else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let file_len = meta.len() as usize;
            if file_len == 0
                || file_len > max_file_bytes
                || bytes_used.saturating_add(file_len) > max_total_bytes
            {
                continue;
            }
            let canon = fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
            if !seen_paths.insert(canon) {
                continue;
            }
            if let Ok(bytes) = fs::read(&p) {
                bytes_used = bytes_used.saturating_add(bytes.len());
                files_used = files_used.saturating_add(1);
                let _ = self.register_font_collection_bytes(bytes, budget);
            }
        }
        (files_used, bytes_used)
    }

    fn load_bundled_fallback_fonts(&mut self, budget: &SecurityBudget) {
        let mut dirs: Vec<PathBuf> = Vec::new();
        if let Ok(cwd) = std::env::current_dir() {
            let d = cwd.join("assets").join("fonts");
            if d.is_dir() {
                dirs.push(d);
            }
        }
        if let Ok(exe) = std::env::current_exe() {
            let mut cur = exe.parent();
            for _ in 0..5 {
                if let Some(p) = cur {
                    let cand = p.join("assets").join("fonts");
                    if cand.is_dir() && !dirs.contains(&cand) {
                        dirs.push(cand);
                    }
                    cur = p.parent();
                } else {
                    break;
                }
            }
        }
        let manifest_cand = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("assets")
            .join("fonts");
        if manifest_cand.is_dir() && !dirs.contains(&manifest_cand) {
            dirs.push(manifest_cand);
        }
        let before = self.inner.faces.len();
        for dir in dirs {
            if self.load_font_dir_raw(&dir, budget) > 0 {
                break;
            }
        }
        if self.inner.faces.len() > before {
            self.register_fallback_style_aliases(before);
        }
    }

    fn register_fallback_style_aliases(&mut self, start_idx: usize) {
        #[derive(Default, Clone, Copy)]
        struct StyleQuad {
            regular: Option<usize>,
            bold: Option<usize>,
            italic: Option<usize>,
            bold_italic: Option<usize>,
        }

        impl StyleQuad {
            fn record(&mut self, id: usize, bold: bool, italic: bool) {
                let slot = match (bold, italic) {
                    (false, false) => &mut self.regular,
                    (true, false) => &mut self.bold,
                    (false, true) => &mut self.italic,
                    (true, true) => &mut self.bold_italic,
                };
                if slot.is_none() {
                    *slot = Some(id);
                }
            }

            fn or_quad(self, fallback: Self) -> Self {
                Self {
                    regular: self.regular.or(fallback.regular),
                    bold: self.bold.or(fallback.bold),
                    italic: self.italic.or(fallback.italic),
                    bold_italic: self.bold_italic.or(fallback.bold_italic),
                }
            }

            fn resolve_regular(self) -> Option<usize> {
                self.regular
            }

            fn resolve_bold(self) -> Option<usize> {
                self.bold.or(self.regular)
            }

            fn resolve_italic(self) -> Option<usize> {
                self.italic.or(self.regular)
            }

            fn resolve_bold_italic(self) -> Option<usize> {
                self.bold_italic
                    .or(self.bold)
                    .or(self.italic)
                    .or(self.regular)
            }
        }

        let inner = Arc::make_mut(&mut self.inner);
        let mut generic_prop = StyleQuad::default();
        let mut carlito = StyleQuad::default();
        let mut liberation_sans = StyleQuad::default();
        let mut dejavu_sans = StyleQuad::default();
        let mut liberation_serif = StyleQuad::default();
        let mut liberation_mono = StyleQuad::default();
        let mut generic_mono = StyleQuad::default();
        let mut cjk_kr_preferred = StyleQuad::default();
        let mut cjk_kr_any = StyleQuad::default();

        for (offset, f) in inner.faces[start_idx..].iter().enumerate() {
            let id = start_idx + offset;
            let (ps, fam) = inner
                .face_canon_names
                .get(id)
                .map(|(p, fa)| (p.as_str(), fa.as_str()))
                .unwrap_or(("", ""));
            let bold = f.is_bold();
            let italic = f.is_italic();
            let is_fixed = f.post.as_ref().is_some_and(|p| p.is_fixed_pitch);
            let is_cjk = is_cjk_or_emoji_face(f);

            if is_fixed || fam.contains("mono") || ps.contains("mono") {
                if fam == "liberationmono" || ps.starts_with("liberationmono") {
                    liberation_mono.record(id, bold, italic);
                }
                generic_mono.record(id, bold, italic);
                continue;
            }

            if f.supports_char('한') {
                if fam.contains("notosanskr")
                    || ps.contains("notosanskr")
                    || fam.contains("gothic")
                    || ps.contains("gothic")
                    || fam.contains("malgun")
                {
                    cjk_kr_preferred.record(id, bold, italic);
                }
                cjk_kr_any.record(id, bold, italic);
            }

            if !is_cjk {
                generic_prop.record(id, bold, italic);
            }

            if fam == "carlito" || ps.starts_with("carlito") {
                carlito.record(id, bold, italic);
            } else if fam == "liberationsans" || ps.starts_with("liberationsans") {
                liberation_sans.record(id, bold, italic);
            } else if fam == "dejavusans"
                || (ps.starts_with("dejavusans")
                    && !ps.contains("mono")
                    && !ps.contains("condensed"))
            {
                dejavu_sans.record(id, bold, italic);
            } else if fam == "liberationserif" || ps.starts_with("liberationserif") {
                liberation_serif.record(id, bold, italic);
            }
        }

        if generic_prop.regular.is_none() {
            for (offset, f) in inner.faces[start_idx..].iter().enumerate() {
                if !f.is_bold() && !f.is_italic() {
                    generic_prop.regular = Some(start_idx + offset);
                    break;
                }
            }
        }

        let sans_quad = if liberation_sans.regular.is_some() {
            liberation_sans.or_quad(generic_prop)
        } else {
            generic_prop
        };
        let calibri_quad = if carlito.regular.is_some() {
            carlito.or_quad(generic_prop)
        } else {
            generic_prop
        };
        let lucida_quad = if dejavu_sans.regular.is_some() {
            dejavu_sans
        } else {
            sans_quad
        };
        let serif_quad = if liberation_serif.regular.is_some() {
            liberation_serif
        } else {
            sans_quad
        };
        let mono_quad = if liberation_mono.regular.is_some() {
            liberation_mono
        } else if generic_mono.regular.is_some() {
            generic_mono
        } else {
            sans_quad
        };
        let cjk_quad = if cjk_kr_preferred.regular.is_some() {
            cjk_kr_preferred
        } else if cjk_kr_any.regular.is_some() {
            cjk_kr_any
        } else {
            sans_quad
        };

        let mut bind_quad = |quad: StyleQuad,
                             reg_aliases: &[&str],
                             bold_aliases: &[&str],
                             italic_aliases: &[&str],
                             bold_italic_aliases: &[&str]| {
            if let Some(id) = quad.resolve_regular() {
                for &alias in reg_aliases {
                    inner.alias_to_face.entry(alias.to_string()).or_insert(id);
                }
            }
            if let Some(id) = quad.resolve_bold() {
                for &alias in bold_aliases {
                    inner.alias_to_face.entry(alias.to_string()).or_insert(id);
                }
            }
            if let Some(id) = quad.resolve_italic() {
                for &alias in italic_aliases {
                    inner.alias_to_face.entry(alias.to_string()).or_insert(id);
                }
            }
            if let Some(id) = quad.resolve_bold_italic() {
                for &alias in bold_italic_aliases {
                    inner.alias_to_face.entry(alias.to_string()).or_insert(id);
                }
            }
        };

        bind_quad(
            sans_quad,
            &[
                "helveticaneue",
                "helvetica",
                "arial",
                "arialmt",
                "arialunicodems",
                "sansserif",
            ],
            &[
                "helveticaneuebold",
                "helveticabold",
                "arialbold",
                "arialboldmt",
            ],
            &[
                "helveticaneueitalic",
                "helveticaitalic",
                "helveticaoblique",
                "arialitalic",
                "arialitalicmt",
            ],
            &[
                "helveticaneuebolditalic",
                "helveticabolditalic",
                "helveticaboldoblique",
                "arialbolditalic",
                "arialbolditalicmt",
            ],
        );
        bind_quad(
            calibri_quad,
            &["calibri"],
            &["calibribold"],
            &["calibriitalic"],
            &["calibribolditalic"],
        );
        bind_quad(
            lucida_quad,
            &["lucidagrande"],
            &["lucidagrandebold"],
            &["lucidagrandeitalic"],
            &["lucidagrandebolditalic"],
        );
        bind_quad(
            serif_quad,
            &["timesroman", "timesnewromanpsmt", "georgia"],
            &["timesbold", "timesnewromanpsboldmt", "georgiabold"],
            &["timesitalic", "timesnewromanpsitalicmt", "georgiaitalic"],
            &[
                "timesbolditalic",
                "timesnewromanpsbolditalicmt",
                "georgiabolditalic",
            ],
        );
        bind_quad(
            mono_quad,
            &["courier", "couriernewpsmt", "menloregular"],
            &["courierbold", "couriernewpsboldmt", "menlobold"],
            &["courieroblique", "couriernewpsitalicmt", "menloitalic"],
            &[
                "courierboldoblique",
                "couriernewpsbolditalicmt",
                "menlobolditalic",
            ],
        );
        bind_quad(
            cjk_quad,
            &[
                "applesdgothicneo",
                "applesdgothicneoregular",
                "applesdgothicneomedium",
                "applesdgothicneolight",
                "applegothic",
                "nanumgothic",
                "notosanscjkkr",
                "malgungothic",
            ],
            &[
                "applesdgothicneobold",
                "applesdgothicneosemibold",
                "applegothicbold",
                "nanumgothicbold",
                "notosanscjkkrbold",
                "malgungothicbold",
            ],
            &[],
            &[],
        );
    }

    pub fn register_face(&mut self, face: FontFace) -> usize {
        if let Some(existing) = self
            .inner
            .faces
            .iter()
            .position(|f| f.fingerprint == face.fingerprint)
        {
            return existing;
        }
        let inner = Arc::make_mut(&mut self.inner);
        let id = inner.faces.len();
        let ps = canonical_font_key(&face.names.postscript_name);
        let fam = canonical_font_key(face.names.effective_family());
        let full = canonical_font_key(&face.names.full_name);
        let ps_weight = extract_explicit_weight(&ps);
        let is_true_bold = face.weight_class() >= 650
            || face
                .os2
                .as_ref()
                .is_some_and(|o| (o.fs_selection & 0x0020) != 0)
            || face.head.is_mac_bold();

        let is_regular_face = !is_true_bold && !face.is_italic() && ps_weight.is_none();

        for key in [ps.clone(), full] {
            if !key.is_empty() {
                inner.alias_to_face.entry(key).or_insert(id);
            }
        }
        if !fam.is_empty() {
            match inner.alias_to_face.get(&fam).copied() {
                None => {
                    inner.alias_to_face.insert(fam.clone(), id);
                }
                Some(existing_id) if is_regular_face => {
                    if let Some(existing) = inner.faces.get(existing_id) {
                        let existing_ps = inner
                            .face_canon_names
                            .get(existing_id)
                            .map(|(p, _)| p.as_str())
                            .unwrap_or("");
                        let existing_regular = !existing.is_bold()
                            && !existing.is_italic()
                            && extract_explicit_weight(existing_ps).is_none();
                        if !existing_regular {
                            inner.alias_to_face.insert(fam.clone(), id);
                        }
                    }
                }
                Some(_) => {}
            }
        }
        if ps.starts_with("applesdgothicneo") && ps_weight.is_none() && !is_true_bold {
            inner
                .alias_to_face
                .entry("applesdgothicneo".to_string())
                .or_insert(id);
        }
        if let Some(wt) = ps_weight {
            if !fam.is_empty() {
                let suf = if face.is_italic() {
                    format!("{}italic", wt.canonical_suffix())
                } else {
                    wt.canonical_suffix().to_string()
                };
                inner
                    .alias_to_face
                    .entry(format!("{}{}", fam, suf))
                    .or_insert(id);
            }
        } else if is_true_bold && face.is_italic() && !fam.is_empty() {
            inner
                .alias_to_face
                .entry(format!("{}bolditalic", fam))
                .or_insert(id);
        } else if is_true_bold && !fam.is_empty() {
            inner
                .alias_to_face
                .entry(format!("{}bold", fam))
                .or_insert(id);
        } else if face.is_italic() && !fam.is_empty() {
            inner
                .alias_to_face
                .entry(format!("{}italic", fam))
                .or_insert(id);
        }
        inner.fallback_order.push(id);
        inner.face_canon_names.push((ps, fam));
        inner.faces.push(face);
        id
    }

    pub fn add_alias(&mut self, alias_name: &str, face_id: usize) {
        if face_id < self.inner.faces.len() {
            Arc::make_mut(&mut self.inner)
                .alias_to_face
                .insert(canonical_font_key(alias_name), face_id);
        }
    }

    #[inline]
    pub fn face(&self, face_id: usize) -> Option<&FontFace> {
        self.inner.faces.get(face_id)
    }

    #[inline]
    pub fn face_count(&self) -> usize {
        self.inner.faces.len()
    }

    pub fn resolve_font_style(
        &self,
        pages_font_name: &str,
        bold: bool,
        italic: bool,
        monospace: bool,
    ) -> Option<(usize, &FontFace)> {
        let inner = &self.inner;
        if inner.faces.is_empty() {
            return None;
        }
        let eff_name = if monospace && pages_font_name.is_empty() {
            "Menlo-Regular"
        } else if pages_font_name.is_empty() {
            "HelveticaNeue"
        } else {
            pages_font_name
        };
        let key = canonical_font_key(eff_name);
        let explicit_weight = extract_explicit_weight(&key);
        let base_family = strip_style_suffix(&key);

        if let Some(wt) = explicit_weight {
            let preserve_explicit = wt.preserves_under_bold_flag() || !bold;
            if preserve_explicit {
                for cand in explicit_weight_alias_candidates(base_family, wt, italic) {
                    if let Some(&id) = inner.alias_to_face.get(cand.as_str()) {
                        return Some((id, &inner.faces[id]));
                    }
                }
                if !italic {
                    if let Some(&id) = inner.alias_to_face.get(key.as_str()) {
                        return Some((id, &inner.faces[id]));
                    }
                }
            }
        }

        let mapped = map_pages_postscript_alias_styled(&key, bold, italic, monospace);
        for candidate in [mapped.as_ref(), key.as_str()] {
            if candidate.is_empty() {
                continue;
            }
            if let Some(&id) = inner.alias_to_face.get(candidate) {
                return Some((id, &inner.faces[id]));
            }
        }
        if matches!(base_family, "times" | "timesroman") {
            let tnr = map_pages_postscript_alias_styled("timesnewroman", bold, italic, false);
            if let Some(&id) = inner.alias_to_face.get(tnr.as_ref()) {
                return Some((id, &inner.faces[id]));
            }
        }

        let target_weight = match explicit_weight {
            Some(wt) if wt.preserves_under_bold_flag() || !bold => wt.os2_weight(),
            _ if bold => 700,
            _ => 400,
        };
        let mut best: Option<(i32, usize)> = None;
        for (id, face) in inner.faces.iter().enumerate() {
            let (ps, fam) = &inner.face_canon_names[id];
            let mut score = 0i32;
            if !base_family.is_empty() && (ps.contains(base_family) || fam.contains(base_family)) {
                score += 200;
            } else if monospace
                && (ps.contains("menlo")
                    || ps.contains("mono")
                    || ps.contains("courier")
                    || ps.contains("consola"))
            {
                score += 180;
            } else if !monospace
                && (ps.contains("helveticaneue")
                    || ps.contains("helvetica")
                    || ps.contains("liberationsans")
                    || ps.contains("arial"))
            {
                score += 60;
            }
            let wt_diff = (face.weight_class() as i32 - target_weight).abs();
            if wt_diff <= 30 {
                score += 70;
            } else if wt_diff <= 120 {
                score += 35;
            } else if face.is_bold() == bold {
                score += 20;
            }
            if face.is_italic() == italic {
                score += 35;
            }
            if best.is_none_or(|(bs, _)| score > bs) {
                best = Some((score, id));
            }
        }
        best.map(|(_, id)| (id, &inner.faces[id]))
            .or_else(|| inner.faces.first().map(|f| (0, f)))
    }

    pub fn resolve_pages_font(
        &self,
        pages_font_name: &str,
        bold: bool,
    ) -> Option<(usize, &FontFace)> {
        let inner = &self.inner;
        let key = canonical_font_key(pages_font_name);
        let explicit_weight = extract_explicit_weight(&key);
        if let Some(wt) = explicit_weight {
            if wt.preserves_under_bold_flag() || !bold {
                let base_family = strip_style_suffix(&key);
                for cand in explicit_weight_alias_candidates(base_family, wt, false) {
                    if let Some(&id) = inner.alias_to_face.get(cand.as_str()) {
                        return Some((id, &inner.faces[id]));
                    }
                }
                if let Some(&id) = inner.alias_to_face.get(key.as_str()) {
                    return Some((id, &inner.faces[id]));
                }
            }
        }
        let mapped = map_pages_postscript_alias(&key, bold);
        for candidate in [mapped.as_ref(), key.as_str()] {
            if candidate.is_empty() {
                continue;
            }
            if let Some(&id) = inner.alias_to_face.get(candidate) {
                return Some((id, &inner.faces[id]));
            }
            if let Some((id, face)) = inner.faces.iter().enumerate().find(|(id, _)| {
                let (ps, fam) = &inner.face_canon_names[*id];
                ps.contains(candidate) || fam.contains(candidate)
            }) {
                if !bold || face.is_bold() {
                    return Some((id, face));
                }
                return Some((id, face));
            }
        }
        if bold {
            if let Some((id, f)) = inner.faces.iter().enumerate().find(|(_, f)| f.is_bold()) {
                return Some((id, f));
            }
        }
        inner.faces.first().map(|f| (0, f))
    }

    /// Resolves a styled face and instantiates `wght`/`opsz` variation coordinates when supported.
    #[doc(hidden)]
    pub fn resolve_font_style_for_size(
        &self,
        pages_font_name: &str,
        bold: bool,
        italic: bool,
        monospace: bool,
        font_size_pt: f32,
    ) -> Option<(usize, FontFace)> {
        let (id, face) = self.resolve_font_style(pages_font_name, bold, italic, monospace)?;
        let opsz_tag = SfntTag::from_bytes(*b"opsz");
        if face.has_variation_axis(opsz_tag) && font_size_pt.is_finite() && font_size_pt > 0.0 {
            let target_weight = if bold { 700.0 } else { 400.0 };
            if let Some(varied) = face.with_weight_and_optical_size(target_weight, font_size_pt) {
                return Some((id, varied));
            }
        }
        Some((id, face.clone()))
    }

    pub fn resolve_char_fallback(&self, primary_face_id: usize, ch: char) -> Option<(usize, u16)> {
        self.resolve_char_fallback_for_locale(primary_face_id, ch, None)
    }

    /// Resolves a script- and locale-prioritized fallback face for `ch` using `FallbackScriptGroup`
    /// and `OS/2` `UnicodeRangeMask128` coverage metadata.
    #[doc(hidden)]
    pub fn resolve_char_fallback_for_locale(
        &self,
        primary_face_id: usize,
        ch: char,
        locale: Option<&str>,
    ) -> Option<(usize, u16)> {
        let inner = &self.inner;
        let (primary_bold, primary_italic) = if let Some(primary) = inner.faces.get(primary_face_id)
        {
            let gid = primary.glyph_id(ch);
            if gid != 0 {
                return Some((primary_face_id, gid));
            }
            (primary.is_bold(), primary.is_italic())
        } else {
            (false, false)
        };
        if self.system_emoji_enabled
            && is_color_emoji_candidate(ch)
            && Self::shared_emoji_face().is_some_and(|ef| ef.glyph_id(ch) != 0)
        {
            return None;
        }

        let group = FallbackScriptGroup::classify_char(ch);
        let bit_opt = UnicodeRangeMask128::os2_bit_for_codepoint(ch as u32);
        let emoji_cand = is_color_emoji_candidate(ch);
        let locale_norm = locale.map(|l| l.to_ascii_lowercase());

        let mut best: Option<(i32, usize, u16)> = None;
        for &fid in &inner.fallback_order {
            if fid == primary_face_id {
                continue;
            }
            let face = &inner.faces[fid];
            let gid = face.glyph_id(ch);
            if gid == 0 {
                continue;
            }
            let (ps, fam) = inner
                .face_canon_names
                .get(fid)
                .map(|(p, f)| (p.as_str(), f.as_str()))
                .unwrap_or(("", ""));
            let score = score_fallback_candidate(
                face,
                ps,
                fam,
                group,
                bit_opt,
                emoji_cand,
                primary_bold,
                primary_italic,
                locale_norm.as_deref(),
            );
            if best.is_none_or(|(best_score, _, _)| score > best_score) {
                best = Some((score, fid, gid));
            }
        }
        best.map(|(_, fid, gid)| (fid, gid))
    }

    pub fn register_font_bytes(
        &mut self,
        bytes: Vec<u8>,
        face_index: usize,
        budget: &SecurityBudget,
    ) -> Result<usize, FontError> {
        budget.validate()?;
        let face = FontFace::from_arc(Arc::new(bytes), face_index, budget)?;
        Ok(self.register_face(face))
    }

    pub fn register_font_collection_bytes(
        &mut self,
        bytes: Vec<u8>,
        budget: &SecurityBudget,
    ) -> Result<Vec<usize>, FontError> {
        budget.validate()?;
        let arc = Arc::new(bytes);
        if arc.len() >= 12 && &arc[0..4] == b"ttcf" {
            let ttc = TtcDirectory::parse(&arc, budget)?;
            let mut ids = Vec::with_capacity(ttc.face_offsets.len());
            for idx in 0..ttc.face_offsets.len().min(32) {
                if let Ok(face) = FontFace::from_arc(Arc::clone(&arc), idx, budget) {
                    ids.push(self.register_face(face));
                }
            }
            if ids.is_empty() {
                return Err(FontError::EmptyTtcCollection);
            }
            return Ok(ids);
        }
        let face = FontFace::from_arc(arc, 0, budget)?;
        Ok(vec![self.register_face(face)])
    }

    pub fn discover_default_unicode_face(budget: &SecurityBudget) -> Option<FontFace> {
        if budget.validate().is_err() {
            return None;
        }
        const CANDIDATES: &[(&str, &str)] = &[
            (
                "/System/Library/Fonts/AppleSDGothicNeo.ttc",
                "AppleSDGothicNeo-Regular",
            ),
            ("C:\\Windows\\Fonts\\malgun.ttf", "Malgun"),
            (
                "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
                "KR",
            ),
            (
                "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
                "KR",
            ),
            ("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", "DejaVu"),
            ("C:\\Windows\\Fonts\\segoeui.ttf", "Segoe"),
            ("C:\\Windows\\Fonts\\arial.ttf", "Arial"),
            ("/System/Library/Fonts/Helvetica.ttc", "Helvetica"),
        ];
        let cached = SHARED_DEFAULT_UNICODE_FACE.get_or_init(|| {
            let default_budget = SecurityBudget::strict_default();
            Self::discover_first_face_with_len(CANDIDATES, false, &default_budget)
        });
        if let Some((raw_len, face)) = cached {
            if budget.check_total_bytes(*raw_len).is_ok() {
                return Some(face.clone());
            }
        } else if budget.max_total_bytes() <= SecurityBudget::strict_default().max_total_bytes() {
            return None;
        }
        Self::discover_first_face_with_len(CANDIDATES, false, budget).map(|(_, face)| face)
    }

    /// Finds the first installed bold system face from the default Unicode fallback families.
    ///
    /// Only faces flagged bold are returned, so a regular member of a collection never stands
    /// in for the bold weight.
    pub fn discover_default_unicode_bold_face(budget: &SecurityBudget) -> Option<FontFace> {
        if budget.validate().is_err() {
            return None;
        }
        const CANDIDATES: &[(&str, &str)] = &[
            (
                "/System/Library/Fonts/AppleSDGothicNeo.ttc",
                "AppleSDGothicNeo-Bold",
            ),
            ("C:\\Windows\\Fonts\\malgunbd.ttf", "Malgun"),
            ("/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc", "KR"),
            ("/usr/share/fonts/truetype/noto/NotoSansCJK-Bold.ttc", "KR"),
            (
                "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
                "DejaVu",
            ),
            ("C:\\Windows\\Fonts\\segoeuib.ttf", "Segoe"),
            ("C:\\Windows\\Fonts\\arialbd.ttf", "Arial"),
            ("/System/Library/Fonts/Helvetica.ttc", "Helvetica-Bold"),
        ];
        let cached = SHARED_DEFAULT_UNICODE_BOLD_FACE.get_or_init(|| {
            let default_budget = SecurityBudget::strict_default();
            Self::discover_first_face_with_len(CANDIDATES, true, &default_budget)
        });
        if let Some((raw_len, face)) = cached {
            if budget.check_total_bytes(*raw_len).is_ok() {
                return Some(face.clone());
            }
        } else if budget.max_total_bytes() <= SecurityBudget::strict_default().max_total_bytes() {
            return None;
        }
        Self::discover_first_face_with_len(CANDIDATES, true, budget).map(|(_, face)| face)
    }

    fn discover_first_face_with_len(
        candidates: &[(&str, &str)],
        require_bold: bool,
        budget: &SecurityBudget,
    ) -> Option<(usize, FontFace)> {
        for &(path_str, query) in candidates {
            let p = Path::new(path_str);
            if !p.exists() {
                continue;
            }
            let Ok(bytes) = fs::read(p).map(Arc::new) else {
                continue;
            };
            let raw_len = bytes.len();
            let face = if require_bold {
                FontFace::from_arc_matching(bytes, query, budget)
                    .ok()
                    .filter(FontFace::is_bold)
            } else {
                FontFace::from_arc_matching(Arc::clone(&bytes), query, budget)
                    .or_else(|_| FontFace::from_arc(bytes, 0, budget))
                    .ok()
            };
            if let Some(f) = face {
                return Some((raw_len, f));
            }
        }
        None
    }

    pub fn discover_system_font_paths() -> Vec<PathBuf> {
        let candidates = [
            "/System/Library/Fonts/AppleSDGothicNeo.ttc",
            "/System/Library/Fonts/PingFang.ttc",
            "/System/Library/Fonts/Hiragino Sans GB.ttc",
            "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc",
            "/System/Library/Fonts/STHeiti Light.ttc",
            "/System/Library/Fonts/Supplemental/Songti.ttc",
            "/System/Library/Fonts/Supplemental/AppleMyungjo.ttf",
            "/System/Library/Fonts/NewYork.ttf",
            "/System/Library/Fonts/Helvetica.ttc",
            "/System/Library/Fonts/Menlo.ttc",
            "/System/Library/Fonts/GeezaPro.ttc",
            "/System/Library/Fonts/Supplemental/Damascus.ttc",
            "/System/Library/Fonts/ArialHB.ttc",
            "/System/Library/Fonts/SFNS.ttf",
            "/System/Library/Fonts/Supplemental/Arial.ttf",
            "/System/Library/Fonts/Supplemental/Times New Roman.ttf",
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc",
            "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "C:\\Windows\\Fonts\\malgun.ttf",
            "C:\\Windows\\Fonts\\malgunbd.ttf",
            "C:\\Windows\\Fonts\\segoeui.ttf",
            "C:\\Windows\\Fonts\\arial.ttf",
            "C:\\Windows\\Fonts\\times.ttf",
            "C:\\Windows\\Fonts\\consola.ttf",
        ];
        candidates
            .iter()
            .map(PathBuf::from)
            .filter(|p| p.exists())
            .collect()
    }
}

#[allow(clippy::too_many_arguments)]
fn score_fallback_candidate(
    face: &FontFace,
    ps: &str,
    fam: &str,
    group: FallbackScriptGroup,
    bit_opt: Option<u32>,
    emoji_cand: bool,
    primary_bold: bool,
    primary_italic: bool,
    locale: Option<&str>,
) -> i32 {
    let mut score = 0i32;

    if ps.contains("lastresort") || fam.contains("lastresort") {
        score -= 2_000;
    }

    if face.is_bold() == primary_bold {
        score += 400;
    }
    if face.is_italic() == primary_italic {
        score += 50;
    }

    if let Some(bit) = bit_opt {
        if let Some(os2) = &face.os2 {
            if os2.unicode_range.has_bit(bit) {
                score += 120;
            }
        }
    }

    let has = |needle: &str| ps.contains(needle) || fam.contains(needle);
    let is_cjk_named = has("applesdgothicneo")
        || has("applemyungjo")
        || has("pingfang")
        || has("hiragino")
        || has("hiramin")
        || has("stheiti")
        || has("songti")
        || has("notosanscjk")
        || has("notosanskr")
        || has("notosansjp")
        || has("notosanssc")
        || has("notosanstc")
        || has("malgun")
        || has("yahei");

    match group {
        FallbackScriptGroup::KoreanHangul => {
            if has("applesdgothicneo")
                || has("notosanskr")
                || has("notosanscjkkr")
                || has("malgun")
                || has("nanum")
            {
                score += 550;
            } else if has("applemyungjo") {
                score += 480;
            } else if is_cjk_named {
                score += 220;
            } else if has("arialunicode") {
                score += 140;
            }
        }
        FallbackScriptGroup::JapaneseKana => {
            if has("hiragino")
                || has("hiramin")
                || has("aquakana")
                || has("notosansjp")
                || has("notosanscjkjp")
                || has("yugothic")
                || has("meiryo")
            {
                score += 550;
            } else if has("pingfang") || has("applesdgothicneo") || has("notosanskr") {
                score += 260;
            } else if has("arialunicode") {
                score += 140;
            }
        }
        FallbackScriptGroup::CjkIdeograph => {
            let loc = locale.unwrap_or("");
            if loc.starts_with("ja") {
                if has("hiragino") || has("hiramin") || has("notosansjp") || has("notosanscjkjp") {
                    score += 580;
                } else if has("pingfang") || has("stheiti") || has("songti") {
                    score += 320;
                } else if has("applesdgothicneo") || has("notosanskr") {
                    score += 240;
                }
            } else if loc.starts_with("ko") {
                if has("applesdgothicneo")
                    || has("applemyungjo")
                    || has("notosanskr")
                    || has("notosanscjkkr")
                    || has("malgun")
                {
                    score += 580;
                } else if has("hiragino") || has("pingfang") || has("songti") {
                    score += 300;
                }
            } else if loc.starts_with("zh-hant")
                || loc.starts_with("zh_hant")
                || loc.starts_with("zh-tw")
                || loc.starts_with("zh-hk")
            {
                if has("pingfangtc")
                    || has("pingfanghk")
                    || has("songtitc")
                    || has("stheititc")
                    || has("notosanstc")
                {
                    score += 580;
                } else if has("pingfang") || has("stheiti") || has("songti") || has("hiragino") {
                    score += 340;
                }
            } else if loc.starts_with("zh") {
                if has("pingfangsc")
                    || has("pingfang")
                    || has("hiraginosansgb")
                    || has("stheitisc")
                    || has("songtisc")
                    || has("notosanssc")
                    || has("yahei")
                {
                    score += 580;
                } else if is_cjk_named {
                    score += 320;
                }
            } else if has("pingfang")
                || has("hiragino")
                || has("applesdgothicneo")
                || has("stheiti")
                || has("songti")
                || has("notosanscjk")
                || has("notosanskr")
                || has("notosanssc")
                || has("notosansjp")
                || has("malgun")
                || has("yahei")
            {
                score += 520;
            } else if has("arialunicode") {
                score += 200;
            }
        }
        FallbackScriptGroup::Arabic => {
            if has("geezapro")
                || has("sfarabic")
                || has("damascus")
                || has("notonastaliq")
                || has("notosansarabic")
            {
                score += 580;
            } else if has("dejavusans") {
                score += 420;
            } else if has("arialunicode") {
                score += 200;
            }
        }
        FallbackScriptGroup::Hebrew => {
            if has("lucidagrande") {
                score += 600;
            } else if has("arialhebrew")
                || has("arialhb")
                || has("sfhebrew")
                || has("notosanshebrew")
            {
                score += 560;
            } else if has("dejavusans") {
                score += 400;
            } else if has("arialunicode") {
                score += 200;
            }
        }
        FallbackScriptGroup::CyrillicGreek => {
            if has("helveticaneue")
                || has("helvetica")
                || has("arial")
                || has("timesnewroman")
                || has("liberationsans")
                || has("liberationserif")
                || has("dejavusans")
                || has("carlito")
                || has("sfns")
                || has("newyork")
            {
                score += 460;
            } else if is_cjk_named {
                score -= 180;
            }
        }
        FallbackScriptGroup::IndicThai => {
            if has("kohinoor")
                || has("thonburi")
                || has("mukta")
                || has("sfindia")
                || has("notosansdevanagari")
                || has("notosansthai")
            {
                score += 550;
            } else if has("dejavusans") || has("arialunicode") {
                score += 260;
            }
        }
        FallbackScriptGroup::SymbolsEmoji => {
            let is_color = face.sbix.is_some() || face.colr.is_some() || face.cbdt_cblc.is_some();
            if emoji_cand && is_color {
                score += 650;
            } else if has("applesymbols")
                || has("symbol")
                || has("zapfdingbats")
                || has("dejavusans")
                || has("lucidagrande")
            {
                score += 480;
            } else if has("arialunicode") {
                score += 220;
            }
        }
        FallbackScriptGroup::Latin => {
            if has("helveticaneue")
                || has("helvetica")
                || has("sfns")
                || has("newyork")
                || has("arial")
                || has("timesnewroman")
                || has("liberationsans")
                || has("carlito")
                || has("dejavusans")
            {
                score += 440;
            } else if is_cjk_named {
                score -= 140;
            }
        }
    }

    score
}

pub fn canonical_font_key(name: &str) -> String {
    let mut s = String::with_capacity(name.len());
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            s.push(ch.to_ascii_lowercase());
        } else if (ch as u32) >= 0x80 && !ch.is_whitespace() {
            s.push(ch);
        }
    }
    s
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExplicitWeight {
    Thin,
    UltraLight,
    Light,
    Medium,
    SemiBold,
    DemiBold,
    ExtraBold,
    Heavy,
    Black,
}

impl ExplicitWeight {
    const fn canonical_suffix(self) -> &'static str {
        match self {
            Self::Thin => "thin",
            Self::UltraLight => "ultralight",
            Self::Light => "light",
            Self::Medium => "medium",
            Self::SemiBold => "semibold",
            Self::DemiBold => "demibold",
            Self::ExtraBold => "extrabold",
            Self::Heavy => "heavy",
            Self::Black => "black",
        }
    }

    const fn os2_weight(self) -> i32 {
        match self {
            Self::Thin => 200,
            Self::UltraLight => 100,
            Self::Light => 300,
            Self::Medium => 500,
            Self::SemiBold | Self::DemiBold => 600,
            Self::ExtraBold => 800,
            Self::Heavy | Self::Black => 900,
        }
    }

    const fn preserves_under_bold_flag(self) -> bool {
        matches!(
            self,
            Self::SemiBold | Self::DemiBold | Self::ExtraBold | Self::Heavy | Self::Black
        )
    }
}

fn extract_explicit_weight(canon: &str) -> Option<ExplicitWeight> {
    let trimmed = canon
        .strip_suffix("italic")
        .or_else(|| canon.strip_suffix("oblique"))
        .unwrap_or(canon);
    for (suf, wt) in [
        ("ultralight", ExplicitWeight::UltraLight),
        ("extrabold", ExplicitWeight::ExtraBold),
        ("semibold", ExplicitWeight::SemiBold),
        ("demibold", ExplicitWeight::DemiBold),
        ("medium", ExplicitWeight::Medium),
        ("light", ExplicitWeight::Light),
        ("thin", ExplicitWeight::Thin),
        ("heavy", ExplicitWeight::Heavy),
        ("black", ExplicitWeight::Black),
    ] {
        if let Some(prefix) = trimmed.strip_suffix(suf) {
            if !prefix.is_empty() {
                return Some(wt);
            }
        }
    }
    None
}

fn explicit_weight_alias_candidates(
    base_family: &str,
    wt: ExplicitWeight,
    italic: bool,
) -> Vec<String> {
    let norm_base = match base_family {
        "applegothic" | "nanumgothic" | "notosanscjkkr" | "malgungothic" => "applesdgothicneo",
        other => other,
    };
    let suf = wt.canonical_suffix();
    let mut out = Vec::with_capacity(4);
    if italic {
        out.push(format!("{}{}italic", norm_base, suf));
        out.push(format!("{}{}oblique", norm_base, suf));
    }
    out.push(format!("{}{}", norm_base, suf));
    if wt == ExplicitWeight::SemiBold {
        if italic {
            out.push(format!("{}demibolditalic", norm_base));
        }
        out.push(format!("{}demibold", norm_base));
    } else if wt == ExplicitWeight::DemiBold {
        if italic {
            out.push(format!("{}semibolditalic", norm_base));
        }
        out.push(format!("{}semibold", norm_base));
    }
    out
}

fn strip_style_suffix(canon: &str) -> &str {
    let mut cur = canon;
    for _ in 0..3 {
        let mut stripped = false;
        for suf in [
            "bolditalic",
            "boldoblique",
            "ultralightitalic",
            "ultralightoblique",
            "semibolditalic",
            "demibolditalic",
            "mediumitalic",
            "mediumoblique",
            "lightitalic",
            "lightoblique",
            "thinitalic",
            "heavyoblique",
            "italic",
            "oblique",
            "ultralight",
            "extrabold",
            "semibold",
            "demibold",
            "bold",
            "regular",
            "roman",
            "book",
            "light",
            "medium",
            "thin",
            "heavy",
            "black",
            "psmt",
            "mt",
        ] {
            if suf == "roman" && cur.ends_with("newroman") {
                continue;
            }
            if let Some(prefix) = cur.strip_suffix(suf) {
                if !prefix.is_empty() {
                    cur = prefix;
                    stripped = true;
                    break;
                }
            }
        }
        if !stripped {
            break;
        }
    }
    cur
}

fn map_pages_postscript_alias_styled(
    canon: &str,
    bold: bool,
    italic: bool,
    monospace: bool,
) -> Cow<'static, str> {
    let base = strip_style_suffix(canon);
    if base == "courier" {
        return Cow::Borrowed(match (bold, italic) {
            (true, true) => "courierboldoblique",
            (true, false) => "courierbold",
            (false, true) => "courieroblique",
            (false, false) => "courier",
        });
    }
    if base == "couriernew" || base == "couriernewps" {
        return Cow::Borrowed(match (bold, italic) {
            (true, true) => "couriernewpsbolditalicmt",
            (true, false) => "couriernewpsboldmt",
            (false, true) => "couriernewpsitalicmt",
            (false, false) => "couriernewpsmt",
        });
    }
    if monospace || matches!(base, "menlo" | "monaco" | "consolas") {
        return Cow::Borrowed(match (bold, italic) {
            (true, true) => "menlobolditalic",
            (true, false) => "menlobold",
            (false, true) => "menloitalic",
            (false, false) => "menloregular",
        });
    }
    match base {
        "helveticaneue" => Cow::Borrowed(match (bold, italic) {
            (true, true) => "helveticaneuebolditalic",
            (true, false) => "helveticaneuebold",
            (false, true) => "helveticaneueitalic",
            (false, false) => "helveticaneue",
        }),
        "helvetica" => Cow::Borrowed(match (bold, italic) {
            (true, true) => "helveticaboldoblique",
            (true, false) => "helveticabold",
            (false, true) => "helveticaoblique",
            (false, false) => "helvetica",
        }),
        "times" | "timesroman" => Cow::Borrowed(match (bold, italic) {
            (true, true) => "timesbolditalic",
            (true, false) => "timesbold",
            (false, true) => "timesitalic",
            (false, false) => "timesroman",
        }),
        "timesnewroman" | "timesnewromanps" => Cow::Borrowed(match (bold, italic) {
            (true, true) => "timesnewromanpsbolditalicmt",
            (true, false) => "timesnewromanpsboldmt",
            (false, true) => "timesnewromanpsitalicmt",
            (false, false) => "timesnewromanpsmt",
        }),
        "arial" => Cow::Borrowed(match (bold, italic) {
            (true, true) => "arialbolditalicmt",
            (true, false) => "arialboldmt",
            (false, true) => "arialitalicmt",
            (false, false) => "arialmt",
        }),
        "georgia" => Cow::Borrowed(match (bold, italic) {
            (true, true) => "georgiabolditalic",
            (true, false) => "georgiabold",
            (false, true) => "georgiaitalic",
            (false, false) => "georgia",
        }),
        "gillsans" => Cow::Borrowed(match (bold, italic) {
            (true, true) => "gillsansbolditalic",
            (true, false) => "gillsansbold",
            (false, true) => "gillsansitalic",
            (false, false) => "gillsans",
        }),
        "palatino" => Cow::Borrowed(match (bold, italic) {
            (true, true) => "palatinobolditalic",
            (true, false) => "palatinobold",
            (false, true) => "palatinoitalic",
            (false, false) => "palatinoroman",
        }),
        "avenir" => Cow::Borrowed(match (bold, italic) {
            (true, true) => "avenirheavyoblique",
            (true, false) => "avenirheavy",
            (false, true) => "aveniroblique",
            (false, false) => "avenirbook",
        }),
        "avenirnext" => Cow::Borrowed(match (bold, italic) {
            (true, true) => "avenirnextbolditalic",
            (true, false) => "avenirnextbold",
            (false, true) => "avenirnextitalic",
            (false, false) => "avenirnextregular",
        }),
        "optima" => Cow::Borrowed(match (bold, italic) {
            (true, true) => "optimabolditalic",
            (true, false) => "optimabold",
            (false, true) => "optimaitalic",
            (false, false) => "optimaregular",
        }),
        "baskerville" => Cow::Borrowed(match (bold, italic) {
            (true, true) => "baskervillebolditalic",
            (true, false) => "baskervillebold",
            (false, true) => "baskervilleitalic",
            (false, false) => "baskerville",
        }),
        "futura" => Cow::Borrowed(match (bold, italic) {
            (true, _) => "futurabold",
            (false, true) => "futuramediumitalic",
            (false, false) => "futuramedium",
        }),
        "verdana" => Cow::Borrowed(match (bold, italic) {
            (true, true) => "verdanabolditalic",
            (true, false) => "verdanabold",
            (false, true) => "verdanaitalic",
            (false, false) => "verdana",
        }),
        "applesdgothicneo" | "applegothic" | "nanumgothic" | "notosanscjkkr" | "malgungothic" => {
            Cow::Borrowed(if bold {
                "applesdgothicneobold"
            } else {
                "applesdgothicneoregular"
            })
        }
        "pingfangsc" | "pingfang" => Cow::Borrowed(if bold {
            "pingfangscsemibold"
        } else {
            "pingfangscregular"
        }),
        "pingfangtc" => Cow::Borrowed("pingfangtcregular"),
        "pingfanghk" => Cow::Borrowed("pingfanghkregular"),
        "hiraginosans" | "hiraginosansgb" => Cow::Borrowed(if bold {
            "hiraginosansgbw6"
        } else {
            "hiraginosansgbw3"
        }),
        "hiraginomincho" | "hiraminpron" => Cow::Borrowed(if bold {
            "hiraminpronw6"
        } else {
            "hiraminpronw3"
        }),
        "newyork" => Cow::Borrowed(if italic {
            "newyorkregularitalic"
        } else if bold {
            "newyorkbold"
        } else {
            "newyorkregular"
        }),
        "stheiti" | "stheitisc" => Cow::Borrowed(if bold {
            "stheitiscmedium"
        } else {
            "stheitisclight"
        }),
        "songti" | "stsongtisc" => Cow::Borrowed(if bold {
            "stsongtiscbold"
        } else {
            "stsongtiscregular"
        }),
        "applemyungjo" => Cow::Borrowed("applemyungjo"),
        "damascus" => Cow::Borrowed(if bold { "damascusbold" } else { "damascus" }),
        "arialhebrew" | "arialhb" => Cow::Borrowed(if bold {
            "arialhebrewbold"
        } else {
            "arialhebrew"
        }),
        "geezapro" => Cow::Borrowed(if bold { "geezaprobold" } else { "geezapro" }),
        _ => map_pages_postscript_alias(canon, bold),
    }
}

fn map_pages_postscript_alias(canon: &str, bold: bool) -> Cow<'static, str> {
    match canon {
        "helvetica" | "helveticaneue" => {
            Cow::Borrowed(if bold { "helveticabold" } else { "helvetica" })
        }
        "times" | "timesroman" | "timesnewroman" | "timesnewromanpsmt" => {
            Cow::Borrowed("timesnewromanpsmt")
        }
        "arial" | "arialmt" => Cow::Borrowed("arialmt"),
        "applesdgothicneo"
        | "applesdgothicneoregular"
        | "applegothic"
        | "nanumgothic"
        | "notosanscjkkr"
        | "malgungothic" => Cow::Borrowed(if bold {
            "applesdgothicneobold"
        } else {
            "applesdgothicneoregular"
        }),
        "courier" => Cow::Borrowed(if bold { "courierbold" } else { "courier" }),
        "couriernew" | "couriernewpsmt" => Cow::Borrowed(if bold {
            "couriernewpsboldmt"
        } else {
            "couriernewpsmt"
        }),
        "menlo" | "monaco" => Cow::Borrowed("menloregular"),
        _ => {
            if bold && !canon.ends_with("bold") {
                Cow::Owned(format!("{}bold", canon))
            } else {
                Cow::Owned(canon.to_string())
            }
        }
    }
}

static HELVETICA_NEUE_MEDIUM_ASCII_W1000: [u16; 95] = [
    278, 278, 444, 556, 556, 1000, 648, 278, 278, 278, 370, 600, 278, 389, 278, 352, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 278, 278, 600, 600, 600, 556, 800, 667, 704, 722, 722, 630,
    593, 759, 722, 278, 537, 685, 574, 889, 722, 760, 667, 760, 704, 648, 593, 722, 611, 944, 648,
    648, 630, 296, 352, 296, 600, 500, 241, 556, 611, 556, 611, 556, 315, 593, 574, 241, 241, 537,
    241, 870, 574, 593, 611, 611, 352, 519, 333, 574, 519, 778, 537, 519, 500, 296, 222, 296, 600,
];
static HELVETICA_NEUE_LIGHT_ASCII_W1000: [u16; 95] = [
    278, 241, 370, 556, 556, 889, 611, 278, 241, 241, 352, 600, 278, 370, 278, 333, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 278, 278, 600, 600, 600, 537, 800, 630, 667, 704, 685, 593,
    537, 741, 704, 222, 500, 648, 537, 821, 704, 741, 630, 741, 667, 630, 556, 685, 593, 907, 574,
    611, 574, 241, 333, 241, 600, 500, 185, 519, 574, 519, 574, 519, 259, 556, 537, 185, 185, 500,
    185, 833, 537, 556, 574, 574, 315, 481, 296, 537, 463, 741, 481, 463, 463, 333, 222, 333, 600,
];
static GEORGIA_REG_ASCII_W1000: [u16; 95] = [
    241, 331, 412, 643, 610, 817, 710, 215, 375, 375, 472, 643, 270, 374, 270, 469, 614, 430, 559,
    552, 565, 528, 566, 502, 596, 566, 312, 312, 643, 643, 643, 479, 929, 671, 654, 642, 749, 653,
    599, 725, 815, 390, 518, 694, 604, 927, 767, 744, 610, 744, 702, 561, 619, 756, 667, 976, 710,
    615, 602, 375, 469, 375, 643, 643, 500, 504, 560, 454, 574, 483, 325, 509, 582, 293, 292, 536,
    286, 881, 591, 539, 571, 560, 410, 432, 345, 575, 497, 737, 505, 492, 444, 430, 375, 430, 643,
];
static GEORGIA_BOLD_ASCII_W1000: [u16; 95] = [
    254, 376, 510, 703, 641, 879, 799, 269, 447, 447, 482, 703, 328, 379, 328, 472, 701, 490, 626,
    625, 649, 599, 648, 554, 676, 648, 367, 367, 703, 703, 703, 548, 967, 758, 757, 715, 834, 721,
    671, 807, 913, 446, 595, 817, 686, 1023, 839, 820, 701, 820, 797, 649, 684, 833, 762, 1126,
    809, 732, 689, 447, 472, 447, 703, 703, 500, 596, 646, 531, 663, 572, 393, 577, 680, 354, 346,
    632, 344, 1016, 690, 636, 658, 648, 520, 513, 397, 677, 567, 863, 588, 562, 525, 500, 388, 500,
    703,
];
static HELVETICA_NEUE_REG_ASCII_W1000: [u16; 95] = [
    278, 259, 426, 556, 556, 1000, 630, 278, 259, 259, 352, 600, 278, 389, 278, 333, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 278, 278, 600, 600, 600, 556, 800, 648, 685, 722, 704, 611,
    574, 759, 722, 259, 519, 667, 556, 871, 722, 760, 648, 760, 685, 648, 574, 722, 611, 926, 611,
    648, 611, 259, 333, 259, 600, 500, 222, 537, 593, 537, 593, 537, 296, 574, 556, 222, 222, 519,
    222, 853, 556, 574, 593, 593, 333, 500, 315, 556, 500, 758, 518, 500, 480, 333, 222, 333, 600,
];
static HELVETICA_NEUE_BOLD_ASCII_W1000: [u16; 95] = [
    278, 278, 463, 556, 556, 1000, 685, 278, 296, 296, 407, 600, 278, 407, 278, 371, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 278, 278, 600, 600, 600, 556, 800, 685, 704, 741, 741, 648,
    593, 759, 741, 295, 556, 722, 593, 907, 741, 778, 667, 778, 722, 649, 611, 741, 630, 944, 667,
    667, 648, 333, 371, 333, 600, 500, 259, 574, 611, 574, 611, 574, 333, 611, 593, 258, 278, 574,
    258, 906, 593, 611, 611, 611, 389, 537, 352, 593, 520, 814, 537, 519, 519, 333, 223, 333, 600,
];
static HELVETICA_REG_ASCII_W2048: [u16; 95] = [
    569, 569, 727, 1139, 1139, 1821, 1366, 391, 682, 682, 797, 1196, 569, 682, 569, 569, 1139,
    1139, 1139, 1139, 1139, 1139, 1139, 1139, 1139, 1139, 569, 569, 1196, 1196, 1196, 1139, 2079,
    1366, 1366, 1479, 1479, 1366, 1251, 1593, 1479, 569, 1024, 1366, 1139, 1706, 1479, 1593, 1366,
    1593, 1479, 1366, 1251, 1479, 1366, 1933, 1366, 1366, 1251, 569, 569, 569, 961, 1139, 682,
    1139, 1139, 1024, 1139, 1139, 569, 1139, 1139, 455, 455, 1024, 455, 1706, 1139, 1139, 1139,
    1139, 682, 1024, 569, 1139, 1024, 1479, 1024, 1024, 1024, 684, 532, 684, 1196,
];
static HELVETICA_BOLD_ASCII_W2048: [u16; 95] = [
    569, 682, 971, 1139, 1139, 1821, 1479, 487, 682, 682, 797, 1196, 569, 682, 569, 569, 1139,
    1139, 1139, 1139, 1139, 1139, 1139, 1139, 1139, 1139, 682, 682, 1196, 1196, 1196, 1251, 1997,
    1479, 1479, 1479, 1479, 1366, 1251, 1593, 1479, 569, 1139, 1479, 1251, 1706, 1479, 1593, 1366,
    1593, 1479, 1366, 1251, 1479, 1366, 1933, 1366, 1366, 1251, 682, 569, 682, 1196, 1139, 682,
    1139, 1251, 1139, 1251, 1139, 682, 1251, 1251, 569, 569, 1139, 569, 1821, 1251, 1251, 1251,
    1251, 797, 1139, 682, 1251, 1139, 1593, 1139, 1139, 1024, 797, 573, 797, 1196,
];
static LUCIDA_GRANDE_REG_ASCII_W1000: [u16; 95] = [
    316, 316, 374, 632, 632, 668, 697, 229, 325, 325, 482, 795, 316, 579, 316, 524, 632, 632, 632,
    632, 632, 632, 632, 632, 632, 632, 316, 316, 795, 795, 795, 422, 858, 690, 575, 692, 749, 542,
    536, 723, 735, 288, 311, 653, 533, 861, 739, 777, 553, 777, 632, 539, 632, 693, 654, 855, 626,
    623, 604, 325, 524, 325, 632, 500, 614, 552, 629, 512, 629, 557, 368, 624, 621, 289, 304, 584,
    289, 934, 621, 614, 629, 629, 409, 510, 374, 621, 518, 771, 613, 522, 573, 325, 374, 325, 632,
];
static LUCIDA_GRANDE_BOLD_ASCII_W1000: [u16; 95] = [
    330, 313, 452, 660, 660, 783, 745, 247, 371, 371, 466, 795, 247, 639, 247, 565, 660, 660, 660,
    660, 660, 660, 660, 660, 660, 660, 247, 247, 795, 795, 795, 497, 858, 736, 630, 712, 793, 601,
    574, 746, 780, 332, 418, 710, 582, 908, 769, 823, 613, 824, 690, 571, 690, 736, 699, 904, 667,
    687, 645, 371, 565, 371, 660, 500, 639, 588, 663, 532, 663, 586, 415, 660, 657, 325, 333, 633,
    325, 970, 657, 639, 663, 663, 455, 565, 405, 657, 593, 863, 591, 583, 591, 371, 386, 371, 795,
];
static TIMES_REG_ASCII_W1000: [u16; 95] = [
    250, 333, 408, 500, 500, 833, 778, 180, 333, 333, 500, 564, 250, 333, 250, 278, 500, 500, 500,
    500, 500, 500, 500, 500, 500, 500, 278, 278, 564, 564, 564, 444, 921, 722, 667, 667, 722, 611,
    556, 722, 722, 333, 389, 722, 611, 889, 722, 722, 556, 722, 667, 556, 611, 722, 722, 944, 722,
    722, 611, 333, 278, 333, 469, 500, 333, 444, 500, 444, 500, 444, 333, 500, 500, 278, 278, 500,
    278, 778, 500, 500, 500, 500, 333, 389, 278, 500, 500, 722, 500, 500, 444, 480, 200, 480, 541,
];
static TIMES_BOLD_ASCII_W1000: [u16; 95] = [
    250, 333, 555, 500, 500, 1000, 833, 278, 333, 333, 500, 570, 250, 333, 250, 278, 500, 500, 500,
    500, 500, 500, 500, 500, 500, 500, 333, 333, 570, 570, 570, 500, 930, 722, 667, 722, 722, 667,
    611, 778, 778, 389, 500, 778, 667, 944, 722, 778, 611, 778, 722, 556, 667, 722, 722, 1000, 722,
    722, 667, 333, 278, 333, 581, 500, 333, 500, 556, 444, 556, 444, 333, 500, 556, 278, 333, 556,
    278, 833, 556, 500, 556, 556, 444, 389, 333, 556, 500, 722, 500, 500, 444, 394, 220, 394, 520,
];
static APPLE_SD_GOTHIC_NEO_REG_ASCII_W1000: [u16; 95] = [
    263, 258, 331, 512, 505, 827, 625, 203, 317, 317, 371, 543, 226, 432, 226, 338, 630, 357, 533,
    536, 555, 499, 554, 490, 575, 554, 284, 284, 577, 523, 576, 451, 883, 605, 586, 570, 650, 550,
    516, 633, 668, 259, 422, 584, 505, 796, 666, 684, 553, 685, 578, 504, 544, 653, 600, 853, 597,
    556, 542, 341, 338, 341, 459, 336, 504, 472, 545, 450, 545, 500, 323, 506, 536, 227, 227, 478,
    227, 803, 536, 534, 545, 542, 346, 415, 350, 530, 492, 728, 477, 482, 451, 364, 282, 364, 533,
];
static APPLE_SD_GOTHIC_NEO_BOLD_ASCII_W1000: [u16; 95] = [
    263, 279, 383, 530, 521, 878, 661, 209, 341, 341, 384, 513, 251, 376, 251, 358, 646, 375, 535,
    536, 587, 513, 577, 515, 594, 577, 274, 274, 487, 534, 487, 435, 902, 650, 621, 586, 680, 574,
    543, 659, 699, 292, 449, 632, 527, 843, 696, 714, 596, 714, 619, 532, 571, 681, 642, 905, 646,
    598, 568, 359, 358, 359, 473, 351, 504, 506, 577, 469, 577, 531, 353, 537, 567, 257, 257, 523,
    257, 844, 567, 565, 577, 576, 377, 445, 377, 561, 532, 770, 523, 524, 479, 377, 286, 377, 648,
];

#[rustfmt::skip]
const HELVETICA_NEUE_ASCII_KERN_1000: &[(u16, i16)] = &[
    (0x4154, -92), (0x4156, -46), (0x4157, -24), (0x4159, -74), (0x4176, -18), (0x4177, -18),
    (0x4179, -18), (0x462C, -157), (0x462E, -157), (0x4641, -55), (0x4C54, -92), (0x4C56, -92),
    (0x4C57, -55), (0x4C59, -111), (0x4C79, -37), (0x502C, -179), (0x502E, -179), (0x5041, -74),
    (0x5254, -18), (0x5256, -18), (0x5257, -18), (0x5259, -37), (0x542C, -111), (0x542D, -129),
    (0x542E, -111), (0x543A, -111), (0x543B, -111), (0x5441, -92), (0x5461, -111), (0x5463, -111),
    (0x5465, -111), (0x546F, -111), (0x5472, -92), (0x5473, -111), (0x5475, -92), (0x5477, -111),
    (0x5479, -111), (0x562C, -129), (0x562D, -55), (0x562E, -129), (0x563A, -46), (0x563B, -46),
    (0x5641, -46), (0x5661, -55), (0x5665, -55), (0x5669, -18), (0x566F, -55), (0x5672, -37),
    (0x5675, -37), (0x5679, -18), (0x572C, -74), (0x572E, -74), (0x573A, -18), (0x573B, -18),
    (0x5741, -24), (0x5761, -37), (0x5765, -57), (0x576F, -57), (0x5772, -18), (0x5775, -18),
    (0x592C, -139), (0x592D, -111), (0x592E, -139), (0x593A, -92), (0x593B, -92), (0x5941, -74),
    (0x5961, -92), (0x5965, -111), (0x5969, -37), (0x596F, -111), (0x5970, -74), (0x5971, -92),
    (0x5975, -74), (0x5976, -55), (0x6666, -18), (0x722C, -92), (0x722D, -55), (0x722E, -92),
    (0x7263, -18), (0x7264, -18), (0x7265, -18), (0x7267, -28), (0x726E, 18), (0x726F, -18),
    (0x7271, -18), (0x762C, -74), (0x762E, -74), (0x772C, -55), (0x772E, -55), (0x792C, -74),
    (0x792E, -74),
];
#[rustfmt::skip]
const HELVETICA_REG_ASCII_KERN_1000: &[(u16, i16)] = &[
    (0x2041, -55), (0x2054, -18), (0x2059, -18), (0x3131, -74), (0x4120, -55), (0x4154, -74),
    (0x4156, -74), (0x4157, -37), (0x4159, -74), (0x4176, -18), (0x4177, -18), (0x4179, -18),
    (0x462C, -111), (0x462E, -111), (0x4641, -55), (0x4C20, -37), (0x4C54, -74), (0x4C56, -74),
    (0x4C57, -74), (0x4C59, -74), (0x4C79, -37), (0x5020, -18), (0x502C, -129), (0x502E, -129),
    (0x5041, -74), (0x5254, -18), (0x5256, -18), (0x5257, -18), (0x5259, -18), (0x5420, -18),
    (0x542C, -111), (0x542D, -55), (0x542E, -111), (0x543A, -111), (0x543B, -111), (0x5441, -74),
    (0x544F, -18), (0x5461, -111), (0x5463, -111), (0x5465, -111), (0x5469, -37), (0x546F, -111),
    (0x5472, -37), (0x5473, -111), (0x5475, -37), (0x5477, -55), (0x5479, -55), (0x562C, -92),
    (0x562D, -55), (0x562E, -92), (0x563A, -37), (0x563B, -37), (0x5641, -74), (0x5661, -74),
    (0x5665, -55), (0x5669, -18), (0x566F, -55), (0x5672, -37), (0x5675, -37), (0x5679, -37),
    (0x572C, -55), (0x572D, -18), (0x572E, -55), (0x573A, -18), (0x573B, -18), (0x5741, -37),
    (0x5761, -37), (0x5765, -18), (0x576F, -18), (0x5772, -18), (0x5775, -18), (0x5779, -9),
    (0x5920, -18), (0x592C, -129), (0x592D, -92), (0x592E, -129), (0x593A, -55), (0x593B, -65),
    (0x5941, -74), (0x5961, -74), (0x5965, -92), (0x5969, -37), (0x596F, -92), (0x5970, -74),
    (0x5971, -92), (0x5975, -55), (0x5976, -55), (0x6666, -18), (0x722C, -55), (0x722E, -55),
    (0x762C, -74), (0x762E, -74), (0x772C, -55), (0x772E, -55), (0x792C, -74), (0x792E, -74),
];
#[rustfmt::skip]
const HELVETICA_BOLD_ASCII_KERN_1000: &[(u16, i16)] = &[
    (0x2041, -37), (0x2059, -18), (0x3131, -55), (0x4120, -37), (0x4154, -74), (0x4156, -74),
    (0x4157, -55), (0x4159, -92), (0x4176, -37), (0x4177, -18), (0x4179, -37), (0x462C, -111),
    (0x462E, -111), (0x4641, -55), (0x4C20, -18), (0x4C54, -74), (0x4C56, -74), (0x4C57, -55),
    (0x4C59, -92), (0x4C79, -37), (0x5020, -18), (0x502C, -129), (0x502E, -129), (0x5041, -74),
    (0x5256, -18), (0x5257, -18), (0x5259, -37), (0x542C, -111), (0x542D, -55), (0x542E, -111),
    (0x543A, -111), (0x543B, -111), (0x5441, -74), (0x544F, -18), (0x5461, -74), (0x5463, -74),
    (0x5465, -74), (0x5469, -18), (0x546F, -74), (0x5472, -55), (0x5473, -74), (0x5475, -74),
    (0x5477, -74), (0x5479, -74), (0x562C, -92), (0x562D, -55), (0x562E, -92), (0x563A, -55),
    (0x563B, -55), (0x5641, -74), (0x5661, -55), (0x5665, -55), (0x5669, -18), (0x566F, -74),
    (0x5672, -55), (0x5675, -37), (0x5679, -37), (0x572C, -55), (0x572D, -20), (0x572E, -55),
    (0x573A, -18), (0x573B, -18), (0x5741, -55), (0x5761, -37), (0x5765, -18), (0x5769, -9),
    (0x576F, -18), (0x5772, -18), (0x5775, -18), (0x5779, -18), (0x5920, -18), (0x592C, -111),
    (0x592D, -55), (0x592E, -111), (0x593A, -74), (0x593B, -74), (0x5941, -92), (0x5961, -55),
    (0x5965, -55), (0x5969, -37), (0x596F, -74), (0x5970, -55), (0x5971, -74), (0x5975, -55),
    (0x5976, -55), (0x722C, -55), (0x722E, -55), (0x762C, -74), (0x762E, -74), (0x772C, -37),
    (0x772E, -37), (0x792C, -74), (0x792E, -74),
];
#[rustfmt::skip]
const TIMES_REG_ASCII_KERN_1000: &[(u16, i16)] = &[
    (0x2041, -55), (0x2054, -18), (0x2056, -18), (0x2057, -18), (0x2059, -37), (0x3131, -37),
    (0x4120, -55), (0x4154, -111), (0x4156, -129), (0x4157, -80), (0x4159, -92), (0x4176, -74),
    (0x4177, -92), (0x4179, -92), (0x462C, -80), (0x462E, -80), (0x4641, -74), (0x4C20, -37),
    (0x4C54, -92), (0x4C56, -92), (0x4C57, -74), (0x4C59, -100), (0x4C79, -55), (0x5020, -37),
    (0x502C, -111), (0x502E, -111), (0x5041, -92), (0x5254, -60), (0x5256, -80), (0x5257, -55),
    (0x5259, -55), (0x5279, -40), (0x5420, -18), (0x542C, -74), (0x542D, -92), (0x542E, -74),
    (0x543A, -50), (0x543B, -55), (0x5441, -80), (0x544F, -18), (0x5461, -70), (0x5463, -70),
    (0x5465, -70), (0x5469, -35), (0x546F, -70), (0x5472, -35), (0x5473, -70), (0x5475, -35),
    (0x5477, -70), (0x5479, -70), (0x5620, -18), (0x562C, -129), (0x562D, -92), (0x562E, -129),
    (0x563A, -74), (0x563B, -74), (0x5641, -129), (0x5661, -111), (0x5665, -111), (0x5669, -60),
    (0x566F, -129), (0x5672, -60), (0x5675, -60), (0x5679, -111), (0x5720, -18), (0x572C, -92),
    (0x572D, -55), (0x572E, -92), (0x573A, -37), (0x573B, -37), (0x5741, -111), (0x5761, -80),
    (0x5765, -80), (0x5769, -40), (0x576F, -80), (0x5772, -40), (0x5775, -40), (0x5779, -60),
    (0x5920, -37), (0x592C, -129), (0x592D, -111), (0x592E, -129), (0x593A, -92), (0x593B, -92),
    (0x5941, -111), (0x5961, -100), (0x5965, -100), (0x5969, -55), (0x596F, -100), (0x5970, -92),
    (0x5971, -111), (0x5975, -111), (0x5976, -100), (0x6666, -18), (0x722C, -40), (0x722D, -20),
    (0x722E, -55), (0x7267, -18), (0x762C, -65), (0x762E, -65), (0x772C, -65), (0x772E, -65),
    (0x792C, -65), (0x792E, -65),
];
#[rustfmt::skip]
const TIMES_BOLD_ASCII_KERN_1000: &[(u16, i16)] = &[
    (0x2041, -55), (0x2054, -18), (0x2056, -18), (0x2057, -18), (0x2059, -37), (0x3131, -55),
    (0x4120, -55), (0x4154, -74), (0x4156, -129), (0x4157, -111), (0x4159, -92), (0x4176, -74),
    (0x4177, -74), (0x4179, -74), (0x4620, -37), (0x462C, -92), (0x462E, -92), (0x4641, -74),
    (0x4C20, -55), (0x4C54, -92), (0x4C56, -92), (0x4C57, -92), (0x4C59, -92), (0x4C79, -55),
    (0x5020, -55), (0x502C, -92), (0x502E, -92), (0x5041, -74), (0x5254, -35), (0x5256, -35),
    (0x5257, -35), (0x5259, -35), (0x5279, -35), (0x5420, -18), (0x542C, -74), (0x542D, -92),
    (0x542E, -74), (0x543A, -74), (0x543B, -74), (0x5441, -74), (0x544F, -18), (0x5461, -92),
    (0x5463, -92), (0x5465, -92), (0x5469, -18), (0x546F, -92), (0x5472, -74), (0x5473, -92),
    (0x5475, -92), (0x5477, -74), (0x5479, -74), (0x5620, -18), (0x562C, -129), (0x562D, -74),
    (0x562E, -129), (0x563A, -92), (0x563B, -92), (0x5641, -129), (0x564F, -20), (0x5661, -92),
    (0x5665, -92), (0x5669, -37), (0x566F, -92), (0x5672, -74), (0x5675, -92), (0x5679, -92),
    (0x5720, -18), (0x572C, -92), (0x572D, -37), (0x572E, -92), (0x573A, -55), (0x573B, -55),
    (0x5741, -111), (0x5761, -55), (0x5765, -55), (0x5769, -18), (0x576F, -55), (0x5772, -18),
    (0x5775, -18), (0x5779, -37), (0x5920, -37), (0x592C, -92), (0x592D, -92), (0x592E, -92),
    (0x593A, -92), (0x593B, -92), (0x5941, -92), (0x5961, -111), (0x5965, -111), (0x5969, -37),
    (0x596F, -111), (0x5970, -92), (0x5971, -111), (0x5975, -92), (0x5976, -111), (0x7220, -18),
    (0x722C, -92), (0x722D, -37), (0x722E, -92), (0x7263, -18), (0x7265, -18), (0x726F, -18),
    (0x7271, -18), (0x762C, -55), (0x762E, -55), (0x772C, -55), (0x772E, -55), (0x792C, -55),
    (0x792E, -55),
];
#[rustfmt::skip]
const APPLE_SD_GOTHIC_NEO_REG_ASCII_KERN_1000: &[(u16, i16)] = &[
    (0x222C, -92), (0x2234, -62), (0x2241, -69), (0x224A, -115), (0x2261, -28), (0x2264, -46),
    (0x2267, -41), (0x2631, -36), (0x2637, -26), (0x2654, -60), (0x2656, -55), (0x2657, -31),
    (0x2867, 31), (0x286A, 84), (0x2A34, -44), (0x2A41, -73), (0x2A4A, -101), (0x2A67, -42),
    (0x2C22, -98), (0x2C30, -41), (0x2C31, -71), (0x2C34, -41), (0x2C36, -41), (0x2C37, -33),
    (0x2C39, -41), (0x2C43, -36), (0x2C54, -98), (0x2C55, -31), (0x2C56, -90), (0x2C57, -59),
    (0x2C66, -31), (0x2C6A, 41), (0x2C74, -31), (0x2C76, -79), (0x2C77, -71), (0x2C79, -53),
    (0x2D31, -58), (0x2D32, -31), (0x2D33, -36), (0x2D37, -63), (0x2D39, -34), (0x2D41, -31),
    (0x2D4A, -82), (0x2D54, -106), (0x2D56, -65), (0x2D57, -42), (0x2D58, -53), (0x2D78, -41),
    (0x2F2F, -87), (0x2F34, -42), (0x2F41, -52), (0x2F4A, -73), (0x2F61, -47), (0x2F64, -32),
    (0x2F67, -60), (0x2F6D, -32), (0x2F75, -36), (0x2F78, -32), (0x302C, -41), (0x3037, -32),
    (0x3422, -40), (0x3425, -31), (0x342A, -32), (0x342C, -26), (0x3625, -26), (0x362C, -31),
    (0x3631, -30), (0x3726, -32), (0x372C, -100), (0x372D, -42), (0x372F, -55), (0x3734, -35),
    (0x373A, -41), (0x373C, -34), (0x392C, -50), (0x3A31, -52), (0x3A37, -41), (0x3A54, -100),
    (0x3A56, -52), (0x3A57, -26), (0x3A76, -26), (0x3D31, -32), (0x3D37, -41), (0x3E31, -41),
    (0x3E32, -32), (0x3E33, -37), (0x3E37, -55), (0x4031, -30), (0x4037, -32), (0x404A, -42),
    (0x4054, -41), (0x4056, -26), (0x4058, -31), (0x4122, -69), (0x412A, -73), (0x412D, -31),
    (0x4154, -55), (0x4156, -53), (0x4157, -27), (0x4176, -41), (0x4177, -26), (0x452D, -26),
    (0x4574, -27), (0x4576, -41), (0x4577, -27), (0x4626, -37), (0x462C, -82), (0x462F, -53),
    (0x463A, -41), (0x4640, -37), (0x4641, -56), (0x464A, -80), (0x4661, -49), (0x4664, -37),
    (0x4667, -49), (0x466D, -37), (0x4675, -47), (0x4676, -27), (0x4678, -42), (0x4A2C, -35),
    (0x4A4A, -26), (0x4B2D, -53), (0x4B43, -31), (0x4B64, -31), (0x4B76, -41), (0x4B77, -31),
    (0x4C54, -52), (0x4C57, -29), (0x4C59, -46), (0x502A, 26), (0x502C, -110), (0x502F, -34),
    (0x5041, -53), (0x504A, -77), (0x512F, 34), (0x516A, 62), (0x522D, -42), (0x5426, -32),
    (0x542C, -98), (0x542D, -106), (0x542F, -55), (0x543A, -100), (0x5440, -52), (0x5441, -55),
    (0x544A, -73), (0x5461, -76), (0x5464, -75), (0x5467, -80), (0x546D, -70), (0x5474, -34),
    (0x5475, -68), (0x5476, -72), (0x5477, -67), (0x5478, -62), (0x552C, -31), (0x554A, -26),
    (0x5626, -41), (0x562C, -90), (0x562D, -65), (0x562F, -53), (0x563A, -52), (0x5640, -41),
    (0x5641, -53), (0x564A, -65), (0x5661, -42), (0x5664, -46), (0x5667, -47), (0x5678, -26),
    (0x5726, -31), (0x572C, -59), (0x572D, -42), (0x572F, -31), (0x573A, -26), (0x5740, -26),
    (0x5741, -27), (0x574A, -52), (0x5761, -27), (0x5767, -27), (0x582D, -53), (0x5843, -26),
    (0x5864, -26), (0x5876, -41), (0x5B6A, 81), (0x6122, -30), (0x6354, -35), (0x6522, -31),
    (0x6622, 55), (0x6629, 55), (0x662A, 51), (0x662C, -62), (0x663F, 63), (0x665D, 60),
    (0x6667, -26), (0x6729, 31), (0x672F, 46), (0x676A, 68), (0x6A6A, 42), (0x6B2D, -39),
    (0x712F, 26), (0x716A, 41), (0x722A, 25), (0x722C, -67), (0x762C, -79), (0x763A, -26),
    (0x772C, -71), (0x782D, -41),
];
#[rustfmt::skip]
const APPLE_SD_GOTHIC_NEO_BOLD_ASCII_KERN_1000: &[(u16, i16)] = &[
    (0x222C, -96), (0x2234, -65), (0x2241, -75), (0x224A, -121), (0x2261, -30), (0x2264, -45),
    (0x2267, -40), (0x2631, -39), (0x2637, -27), (0x2654, -60), (0x2656, -55), (0x2657, -34),
    (0x2867, 30), (0x286A, 90), (0x2A34, -42), (0x2A41, -75), (0x2A4A, -100), (0x2A67, -40),
    (0x2C22, -107), (0x2C30, -40), (0x2C31, -75), (0x2C34, -40), (0x2C36, -40), (0x2C37, -35),
    (0x2C39, -42), (0x2C43, -35), (0x2C54, -107), (0x2C55, -30), (0x2C56, -97), (0x2C57, -65),
    (0x2C66, -32), (0x2C6A, 42), (0x2C74, -32), (0x2C76, -84), (0x2C77, -73), (0x2C79, -55),
    (0x2D31, -58), (0x2D32, -30), (0x2D33, -35), (0x2D37, -63), (0x2D39, -30), (0x2D41, -32),
    (0x2D4A, -77), (0x2D54, -105), (0x2D56, -63), (0x2D57, -42), (0x2D58, -53), (0x2D78, -42),
    (0x2F2F, -92), (0x2F34, -44), (0x2F41, -55), (0x2F4A, -73), (0x2F61, -49), (0x2F64, -34),
    (0x2F67, -60), (0x2F6D, -32), (0x2F75, -37), (0x2F78, -34), (0x302C, -40), (0x3037, -30),
    (0x3422, -42), (0x3425, -32), (0x342A, -32), (0x3625, -27), (0x362C, -30), (0x3631, -32),
    (0x3726, -34), (0x372C, -105), (0x372D, -42), (0x372F, -55), (0x3734, -34), (0x373A, -40),
    (0x373C, -32), (0x392C, -50), (0x3A31, -48), (0x3A37, -40), (0x3A54, -103), (0x3A56, -53),
    (0x3A57, -27), (0x3D31, -30), (0x3D37, -40), (0x3E31, -40), (0x3E32, -32), (0x3E33, -37),
    (0x3E37, -53), (0x4031, -30), (0x4037, -30), (0x404A, -40), (0x4054, -40), (0x4056, -29),
    (0x4058, -32), (0x4122, -75), (0x412A, -75), (0x412D, -32), (0x4154, -55), (0x4156, -55),
    (0x4157, -29), (0x4176, -44), (0x4177, -29), (0x452D, -27), (0x4576, -40), (0x4577, -27),
    (0x4626, -39), (0x462C, -82), (0x462F, -55), (0x463A, -40), (0x4640, -37), (0x4641, -55),
    (0x464A, -77), (0x4661, -47), (0x4664, -37), (0x4667, -47), (0x466D, -35), (0x4675, -45),
    (0x4678, -40), (0x4A2C, -35), (0x4B2D, -53), (0x4B43, -34), (0x4B64, -34), (0x4B76, -44),
    (0x4B77, -34), (0x4C54, -49), (0x4C57, -29), (0x4C59, -44), (0x502C, -115), (0x502F, -34),
    (0x5041, -55), (0x504A, -79), (0x516A, 63), (0x522D, -40), (0x5426, -34), (0x542C, -107),
    (0x542D, -105), (0x542F, -55), (0x543A, -103), (0x5440, -53), (0x5441, -55), (0x544A, -73),
    (0x5461, -71), (0x5464, -73), (0x5467, -79), (0x546D, -64), (0x5474, -30), (0x5475, -64),
    (0x5476, -66), (0x5477, -64), (0x5478, -59), (0x552C, -30), (0x5626, -47), (0x562C, -97),
    (0x562D, -63), (0x562F, -55), (0x563A, -53), (0x5640, -44), (0x5641, -55), (0x564A, -65),
    (0x5661, -44), (0x5664, -49), (0x5667, -49), (0x5678, -27), (0x5726, -34), (0x572C, -65),
    (0x572D, -42), (0x572F, -34), (0x573A, -27), (0x5740, -29), (0x5741, -29), (0x574A, -53),
    (0x5761, -29), (0x5767, -29), (0x582D, -53), (0x5843, -29), (0x5864, -29), (0x5876, -44),
    (0x5B6A, 84), (0x6122, -30), (0x6354, -30), (0x6522, -32), (0x6622, 50), (0x6629, 50),
    (0x662A, 50), (0x662C, -65), (0x663F, 61), (0x665D, 56), (0x6729, 30), (0x672F, 47),
    (0x676A, 70), (0x6A6A, 44), (0x6B2D, -39), (0x716A, 44), (0x722A, 27), (0x722C, -70),
    (0x762C, -84), (0x772C, -73), (0x782D, -42),
];

/// Clean-room typographic metric calibration applied when a fallback/bundled font
/// substitutes for an unavailable requested document font family.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubstituteFontMetrics {
    pub asc_ratio_x1000: i32,
    pub line_height_x1000: i32,
    pub advance_scale_x1000: i32,
    pub optical_scale_x1000: i32,
    pub fixed_mono_em_x1000: Option<i32>,
    pub ascii_widths: Option<&'static [u16; 95]>,
    pub ascii_upem: u16,
}

impl SubstituteFontMetrics {
    #[inline]
    pub const fn line_height_q26(self, font_size: Q26Pt) -> Q26Pt {
        let v = ((font_size.0 as i64) * (self.line_height_x1000 as i64) + 500) / 1000;
        Q26Pt(if v < font_size.0 as i64 {
            font_size.0
        } else {
            v as i32
        })
    }

    #[inline]
    pub const fn baseline_offset_q26(self, font_size: Q26Pt) -> Q26Pt {
        let v = ((font_size.0 as i64) * (self.asc_ratio_x1000 as i64) + 500) / 1000;
        Q26Pt(v as i32)
    }

    #[inline]
    pub const fn optical_font_size_q26(self, font_size: Q26Pt) -> Q26Pt {
        if self.optical_scale_x1000 == 1000 {
            return font_size;
        }
        let v = ((font_size.0 as i64) * (self.optical_scale_x1000 as i64) + 500) / 1000;
        Q26Pt(if v < 64 { 64 } else { v as i32 })
    }

    #[inline]
    pub const fn scale_advance_q26(self, orig_adv: Q26Pt, font_size: Q26Pt) -> Q26Pt {
        if orig_adv.0 <= 0 {
            return orig_adv;
        }
        if let Some(mono_em) = self.fixed_mono_em_x1000 {
            let v = ((font_size.0 as i64) * (mono_em as i64) + 500) / 1000;
            return Q26Pt(v as i32);
        }
        if self.advance_scale_x1000 == 1000 {
            return orig_adv;
        }
        let v = ((orig_adv.0 as i64) * (self.advance_scale_x1000 as i64) + 500) / 1000;
        Q26Pt(v as i32)
    }

    #[inline]
    pub fn scale_char_advance_q26(self, ch: char, orig_adv: Q26Pt, font_size: Q26Pt) -> Q26Pt {
        if orig_adv.0 <= 0 {
            return orig_adv;
        }
        let code = ch as u32;
        if let Some(mono_em) = self.fixed_mono_em_x1000 {
            if code < 0x0250 {
                let v = ((font_size.0 as i64) * (mono_em as i64) + 500) / 1000;
                return Q26Pt(v as i32);
            }
            return orig_adv;
        }
        if (0x20..=0x7E).contains(&code) {
            if let Some(tbl) = self.ascii_widths {
                let upem = (self.ascii_upem.max(1)) as i64;
                let w = tbl[(code - 0x20) as usize] as i64;
                let v = ((font_size.0 as i64) * w + (upem / 2)) / upem;
                return Q26Pt(v as i32);
            }
        }
        if let Some(punct_w1000) = self.typographic_punct_width_1000(code) {
            let v = ((font_size.0 as i64) * (punct_w1000 as i64) + 500) / 1000;
            return Q26Pt(v as i32);
        }
        if code < 0x0250 {
            self.scale_advance_q26(orig_adv, font_size)
        } else if self.is_cjk_latin_substitute() {
            if code == 0x30FB {
                let v = ((font_size.0 as i64) * 303 + 500) / 1000;
                Q26Pt(v as i32)
            } else if (0x3040..=0x30FF).contains(&code)
                || (0x4E00..=0x9FFF).contains(&code)
                || (0x3400..=0x4DBF).contains(&code)
            {
                let v = ((font_size.0 as i64) * 865 + 500) / 1000;
                Q26Pt(v as i32)
            } else {
                orig_adv
            }
        } else {
            orig_adv
        }
    }

    #[inline]
    fn typographic_punct_width_1000(self, code: u32) -> Option<u16> {
        let tbl = self.ascii_widths?;
        if std::ptr::eq(tbl, &HELVETICA_NEUE_REG_ASCII_W1000)
            || std::ptr::eq(tbl, &HELVETICA_NEUE_MEDIUM_ASCII_W1000)
            || std::ptr::eq(tbl, &HELVETICA_NEUE_LIGHT_ASCII_W1000)
        {
            match code {
                0x2013 => Some(500),
                0x2014 => Some(1000),
                0x2018 | 0x2019 => Some(278),
                0x201C | 0x201D => Some(426),
                0x2022 => Some(350),
                0x2026 => Some(1000),
                _ => None,
            }
        } else if std::ptr::eq(tbl, &HELVETICA_NEUE_BOLD_ASCII_W1000) {
            match code {
                0x2013 => Some(500),
                0x2014 => Some(1000),
                0x2018 | 0x2019 => Some(278),
                0x201C | 0x201D => Some(463),
                0x2022 => Some(350),
                0x2026 => Some(1000),
                _ => None,
            }
        } else if std::ptr::eq(tbl, &HELVETICA_REG_ASCII_W2048)
            || std::ptr::eq(tbl, &HELVETICA_BOLD_ASCII_W2048)
        {
            match code {
                0x2013 => Some(556),
                0x2014 => Some(1000),
                0x2018 | 0x2019 => Some(222),
                0x201C | 0x201D => Some(333),
                0x2022 => Some(350),
                0x2026 => Some(1000),
                _ => None,
            }
        } else if std::ptr::eq(tbl, &LUCIDA_GRANDE_REG_ASCII_W1000) {
            match code {
                0x2013 => Some(500),
                0x2014 => Some(1000),
                0x2018 | 0x2019 => Some(316),
                0x201C | 0x201D => Some(397),
                0x2022 => Some(561),
                0x2026 => Some(1000),
                _ => None,
            }
        } else if std::ptr::eq(tbl, &LUCIDA_GRANDE_BOLD_ASCII_W1000) {
            match code {
                0x2013 => Some(500),
                0x2014 => Some(1000),
                0x2018 | 0x2019 => Some(247),
                0x201C | 0x201D => Some(452),
                0x2022 => Some(624),
                0x2026 => Some(1000),
                _ => None,
            }
        } else if std::ptr::eq(tbl, &APPLE_SD_GOTHIC_NEO_REG_ASCII_W1000) {
            match code {
                0x2013 => Some(385),
                0x2014 => Some(812),
                0x2018 | 0x2019 => Some(188),
                0x201C | 0x201D => Some(329),
                0x2022 | 0x2026 => Some(865),
                _ => None,
            }
        } else if std::ptr::eq(tbl, &APPLE_SD_GOTHIC_NEO_BOLD_ASCII_W1000) {
            match code {
                0x2013 => Some(385),
                0x2014 => Some(812),
                0x2018 | 0x2019 => Some(242),
                0x201C => Some(430),
                0x201D => Some(426),
                0x2022 | 0x2026 => Some(865),
                _ => None,
            }
        } else if std::ptr::eq(tbl, &TIMES_REG_ASCII_W1000)
            || std::ptr::eq(tbl, &TIMES_BOLD_ASCII_W1000)
        {
            match code {
                0x2013 => Some(500),
                0x2014 => Some(1000),
                0x2018 | 0x2019 => Some(333),
                0x201C | 0x201D => Some(444),
                0x2022 => Some(350),
                0x2026 => Some(1000),
                _ => None,
            }
        } else {
            None
        }
    }

    /// Returns the clean-room target-family pair kerning adjustment in 1000-UPEM units for
    /// `(left, right)`, or `0` when the target family has no kerning pair for those characters.
    #[doc(hidden)]
    #[inline]
    pub fn pair_kerning_units_1000(self, left: char, right: char) -> i16 {
        let Some(tbl) = self.ascii_widths else {
            return 0;
        };
        let is_hn = std::ptr::eq(tbl, &HELVETICA_NEUE_REG_ASCII_W1000)
            || std::ptr::eq(tbl, &HELVETICA_NEUE_BOLD_ASCII_W1000)
            || std::ptr::eq(tbl, &HELVETICA_NEUE_MEDIUM_ASCII_W1000)
            || std::ptr::eq(tbl, &HELVETICA_NEUE_LIGHT_ASCII_W1000);
        let is_h_reg = std::ptr::eq(tbl, &HELVETICA_REG_ASCII_W2048);
        let is_h_bold = std::ptr::eq(tbl, &HELVETICA_BOLD_ASCII_W2048);
        let is_t_reg = std::ptr::eq(tbl, &TIMES_REG_ASCII_W1000);
        let is_t_bold = std::ptr::eq(tbl, &TIMES_BOLD_ASCII_W1000);
        let is_asg_reg = std::ptr::eq(tbl, &APPLE_SD_GOTHIC_NEO_REG_ASCII_W1000);
        let is_asg_bold = std::ptr::eq(tbl, &APPLE_SD_GOTHIC_NEO_BOLD_ASCII_W1000);
        if left == '\u{2019}' || right == '\u{2019}' || left == '\u{2018}' || right == '\u{2018}' {
            if is_hn {
                return match (left, right) {
                    ('A', '\u{2019}') | ('L', '\u{2019}') | ('\u{2019}', 's') => -74,
                    ('\u{2019}', 't') => -18,
                    ('f', '\u{2019}') => 18,
                    ('\u{2018}', '\u{2018}') | ('\u{2019}', '\u{2019}') => -95,
                    _ => 0,
                };
            }
            if is_h_reg {
                return match (left, right) {
                    ('A', '\u{2019}') => -74,
                    ('L', '\u{2019}') => -55,
                    ('\u{2019}', ' ') => -37,
                    ('\u{2019}', 's') | ('\u{2018}', '\u{2018}') | ('\u{2019}', '\u{2019}') => -18,
                    ('f', '\u{2019}') => 18,
                    ('r', '\u{2019}') => 37,
                    _ => 0,
                };
            }
            if is_h_bold {
                return match (left, right) {
                    ('A', '\u{2019}') | ('L', '\u{2019}') | ('\u{2019}', ' ') => -55,
                    ('\u{2019}', 's') | ('\u{2018}', '\u{2018}') | ('\u{2019}', '\u{2019}') => -37,
                    ('f', '\u{2019}') => 18,
                    ('r', '\u{2019}') => 37,
                    _ => 0,
                };
            }
            return 0;
        }
        let l = left as u32;
        let r = right as u32;
        if l >= 128 || r >= 128 {
            return 0;
        }
        let kern_tbl: &[(u16, i16)] = if is_hn {
            HELVETICA_NEUE_ASCII_KERN_1000
        } else if is_h_reg {
            HELVETICA_REG_ASCII_KERN_1000
        } else if is_h_bold {
            HELVETICA_BOLD_ASCII_KERN_1000
        } else if is_t_reg {
            TIMES_REG_ASCII_KERN_1000
        } else if is_t_bold {
            TIMES_BOLD_ASCII_KERN_1000
        } else if is_asg_reg {
            APPLE_SD_GOTHIC_NEO_REG_ASCII_KERN_1000
        } else if is_asg_bold {
            APPLE_SD_GOTHIC_NEO_BOLD_ASCII_KERN_1000
        } else {
            return 0;
        };
        let key = ((l as u16) << 8) | (r as u16);
        match kern_tbl.binary_search_by_key(&key, |&(k, _)| k) {
            Ok(idx) => kern_tbl[idx].1,
            Err(_) => 0,
        }
    }

    /// Converts target-family pair kerning for `(left, right)` into `Q26Pt` at `font_size`.
    #[doc(hidden)]
    #[inline]
    pub fn pair_kerning_q26(self, left: char, right: char, font_size: Q26Pt) -> i32 {
        let ku = self.pair_kerning_units_1000(left, right);
        if ku == 0 {
            return 0;
        }
        let num = (ku as i64) * (font_size.0 as i64);
        if num >= 0 {
            ((num + 500) / 1000) as i32
        } else {
            ((num - 500) / 1000) as i32
        }
    }

    /// Returns target-family underline `(offset_ratio, thickness_ratio)` below baseline.
    #[doc(hidden)]
    #[inline]
    pub fn underline_ratios(self) -> (f32, f32) {
        if let Some(tbl) = self.ascii_widths {
            if std::ptr::eq(tbl, &LUCIDA_GRANDE_REG_ASCII_W1000)
                || std::ptr::eq(tbl, &LUCIDA_GRANDE_BOLD_ASCII_W1000)
            {
                return (0.1225, 0.049);
            }
            if std::ptr::eq(tbl, &HELVETICA_REG_ASCII_W2048)
                || std::ptr::eq(tbl, &HELVETICA_BOLD_ASCII_W2048)
            {
                return (0.1005, 0.049);
            }
            if std::ptr::eq(tbl, &HELVETICA_NEUE_REG_ASCII_W1000)
                || std::ptr::eq(tbl, &HELVETICA_NEUE_BOLD_ASCII_W1000)
                || std::ptr::eq(tbl, &HELVETICA_NEUE_MEDIUM_ASCII_W1000)
                || std::ptr::eq(tbl, &HELVETICA_NEUE_LIGHT_ASCII_W1000)
            {
                return (0.100, 0.050);
            }
            if std::ptr::eq(tbl, &APPLE_SD_GOTHIC_NEO_REG_ASCII_W1000)
                || std::ptr::eq(tbl, &APPLE_SD_GOTHIC_NEO_BOLD_ASCII_W1000)
            {
                return (0.085, 0.050);
            }
        }
        (0.114, 0.052)
    }

    #[inline]
    pub const fn outline_x_offset_q26(self, orig_adv: Q26Pt, scaled_adv: Q26Pt) -> i32 {
        let drawn_adv =
            (((orig_adv.0 as i64) * (self.optical_scale_x1000 as i64) + 500) / 1000) as i32;
        (scaled_adv.0 - drawn_adv) / 2
    }

    /// Returns true when this calibration represents a CJK substitute face (such as Noto Sans KR
    /// substituting for a macOS CJK gothic face) whose Hangul/CJK glyphs already match advance
    /// widths while Latin ASCII glyphs require optical X/Y normalization.
    #[doc(hidden)]
    #[inline]
    pub const fn is_cjk_latin_substitute(self) -> bool {
        (self.asc_ratio_x1000 == 940 || self.asc_ratio_x1000 == 920)
            && self.line_height_x1000 == 1220
    }

    /// Computes anisotropic horizontal and vertical em sizes `(size_x, size_y)` and the horizontal
    /// centering shift (in `Q26Pt`) so a substituted glyph silhouette matches the target face's
    /// advance width and optical cap/x-height without inter-glyph overlap.
    #[doc(hidden)]
    #[inline]
    pub const fn outline_anisotropic_xy_q26(
        self,
        orig_adv: Q26Pt,
        target_adv: Q26Pt,
        font_size: Q26Pt,
        is_latin: bool,
        is_bold: bool,
    ) -> (Q26Pt, Q26Pt, i32) {
        if self.is_cjk_latin_substitute() && !is_latin {
            return (font_size, font_size, 0);
        }
        let opt_y = if self.is_cjk_latin_substitute() {
            if is_bold {
                975
            } else {
                965
            }
        } else {
            self.optical_scale_x1000
        };
        let opt_x =
            if is_latin && orig_adv.0 > 0 && target_adv.0 > 0 && self.fixed_mono_em_x1000.is_none()
            {
                let raw_rx =
                    ((target_adv.0 as i64) * 1000 + (orig_adv.0 as i64) / 2) / (orig_adv.0 as i64);
                let (lo, hi) = if self.is_cjk_latin_substitute() {
                    (820i64, 1040i64)
                } else {
                    (
                        if opt_y - 120 > 840 { opt_y - 120 } else { 840 } as i64,
                        if opt_y + 55 < 1065 { opt_y + 55 } else { 1065 } as i64,
                    )
                };
                let clamped = if raw_rx < lo {
                    lo
                } else if raw_rx > hi {
                    hi
                } else {
                    raw_rx
                };
                clamped as i32
            } else {
                opt_y
            };
        let sx_v = ((font_size.0 as i64) * (opt_x as i64) + 500) / 1000;
        let sy_v = ((font_size.0 as i64) * (opt_y as i64) + 500) / 1000;
        let size_x = Q26Pt(if sx_v < 64 { 64 } else { sx_v as i32 });
        let size_y = Q26Pt(if sy_v < 64 { 64 } else { sy_v as i32 });
        let drawn_adv = (((orig_adv.0 as i64) * (opt_x as i64) + 500) / 1000) as i32;
        let shift = (target_adv.0 - drawn_adv) / 2;
        (size_x, size_y, shift)
    }
}

fn is_color_emoji_candidate(ch: char) -> bool {
    matches!(
        ch as u32,
        0x231A..=0x231B
            | 0x23E9..=0x23F3
            | 0x23F8..=0x23FA
            | 0x25AA..=0x25AB
            | 0x25B6
            | 0x25C0
            | 0x25FB..=0x25FE
            | 0x2600..=0x27BF
            | 0x2934..=0x2935
            | 0x2B05..=0x2B07
            | 0x2B1B..=0x2B1C
            | 0x2B50
            | 0x2B55
            | 0x3030
            | 0x303D
            | 0x3297
            | 0x3299
            | 0x1F000..=0x1FAFF
    )
}

fn measure_glyf_ymax_x1000(face: &FontFace, ch: char) -> Option<i32> {
    let gid = face.glyph_id(ch);
    if gid == 0 {
        return None;
    }
    let loca = face.loca.as_ref()?;
    let glyf = face.raw_table(SfntTag::GLYF)?;
    let (start, end) = loca.glyph_range(gid)?;
    if end.saturating_sub(start) < 10 || end > glyf.len() {
        return None;
    }
    let y_max = i16::from_be_bytes([glyf[start + 8], glyf[start + 9]]) as i64;
    if y_max <= 0 {
        return None;
    }
    let upem = face.units_per_em().max(1) as i64;
    Some(((y_max * 1000 + upem / 2) / upem) as i32)
}

fn measure_latin_sample_em_x1000(face: &FontFace) -> i32 {
    const SAMPLE: &[char] = &[
        'a', 'e', 'i', 'n', 'o', 'r', 's', 't', 'h', 'l', 'd', 'c', 'u', 'm', 'p', ' ',
    ];
    let upem = face.units_per_em().max(1) as i64;
    let mut sum = 0i64;
    let mut cnt = 0i64;
    for &ch in SAMPLE {
        let gid = face.glyph_id(ch);
        if gid != 0 {
            sum += face.glyph_advance_units(gid) as i64;
            cnt += 1;
        }
    }
    if cnt == 0 {
        return 450;
    }
    ((sum * 1000) / (cnt * upem)).clamp(250, 900) as i32
}

fn is_cjk_or_emoji_face(face: &FontFace) -> bool {
    if face.sbix.is_some() {
        return true;
    }
    let fam = canonical_font_key(face.names.effective_family());
    let ps = canonical_font_key(&face.names.postscript_name);
    fam.contains("gothic")
        || fam.contains("hiragino")
        || fam.contains("notosanscjk")
        || fam.contains("notosanskr")
        || fam.contains("pretendard")
        || fam.contains("malgun")
        || fam.contains("emoji")
        || fam.contains("geezapro")
        || fam.contains("applesymbols")
        || ps.contains("gothic")
        || ps.contains("hiragino")
        || ps.contains("notosanscjk")
        || ps.contains("notosanskr")
        || ps.contains("pretendard")
        || ps.contains("emoji")
}

fn face_matches_requested_family(req_base: &str, face: &FontFace) -> bool {
    let face_fam = canonical_font_key(face.names.effective_family());
    let face_ps = canonical_font_key(&face.names.postscript_name);
    match req_base {
        "helveticaneue" => face_fam.contains("helveticaneue") || face_ps.contains("helveticaneue"),
        "helvetica" => {
            (face_fam == "helvetica" || face_ps.starts_with("helvetica"))
                && !face_fam.contains("neue")
                && !face_ps.contains("neue")
        }
        "lucidagrande" => face_fam.contains("lucida") || face_ps.contains("lucida"),
        "times" | "timesnewroman" | "timesroman" | "timesnewromanps" => {
            face_fam.contains("times") || face_ps.contains("times")
        }
        "georgia" => face_fam.contains("georgia") || face_ps.contains("georgia"),
        "arial" => face_fam.contains("arial") || face_ps.contains("arial"),
        "arialunicodems" | "arialunicode" => {
            face_fam.contains("arialunicode") || face_ps.contains("arialunicode")
        }
        "menlo" | "monaco" | "consolas" => {
            face_fam.contains("menlo")
                || face_ps.contains("menlo")
                || face_fam.contains("monaco")
                || face_fam.contains("consola")
        }
        "courier" | "couriernew" | "couriernewps" => {
            face_fam.contains("courier") || face_ps.contains("courier")
        }
        "applesdgothicneo" | "applegothic" | "nanumgothic" | "notosanscjkkr" | "malgungothic" => {
            face_fam.contains("gothic")
                || face_fam.contains("noto")
                || face_fam.contains("pretendard")
                || face_fam.contains("hiragino")
                || face_ps.contains("gothic")
                || face_ps.contains("notosanskr")
                || face_ps.contains("pretendard")
        }
        other => !other.is_empty() && (face_fam.contains(other) || face_ps.contains(other)),
    }
}

#[doc(hidden)]
pub fn substitute_font_metrics(
    requested_family: &str,
    resolved_face: &FontFace,
    font_size_pt: f32,
    monospace: bool,
) -> Option<SubstituteFontMetrics> {
    let eff_req = if monospace && requested_family.is_empty() {
        "Menlo-Regular"
    } else if requested_family.is_empty() {
        "HelveticaNeue"
    } else {
        requested_family
    };
    let canon = canonical_font_key(eff_req);
    let explicit_wt = extract_explicit_weight(&canon);
    let base = strip_style_suffix(&canon);
    if matches!(
        base,
        "applesdgothicneo" | "applegothic" | "nanumgothic" | "notosanscjkkr" | "malgungothic"
    ) {
        let face_fam = canonical_font_key(resolved_face.names.effective_family());
        let face_ps = canonical_font_key(&resolved_face.names.postscript_name);
        if face_fam.contains("notosanskr") || face_ps.contains("notosanskr") {
            let bold = resolved_face.is_bold();
            return Some(SubstituteFontMetrics {
                asc_ratio_x1000: if font_size_pt >= 18.0 { 920 } else { 940 },
                line_height_x1000: 1220,
                advance_scale_x1000: 1000,
                optical_scale_x1000: 1000,
                fixed_mono_em_x1000: None,
                ascii_widths: Some(if bold {
                    &APPLE_SD_GOTHIC_NEO_BOLD_ASCII_W1000
                } else {
                    &APPLE_SD_GOTHIC_NEO_REG_ASCII_W1000
                }),
                ascii_upem: 1000,
            });
        }
    }
    if is_cjk_or_emoji_face(resolved_face) {
        return None;
    }
    if face_matches_requested_family(base, resolved_face) {
        return None;
    }

    let face_em = measure_latin_sample_em_x1000(resolved_face);
    let compute_scale = |target_em: i32| -> i32 {
        (((target_em as i64) * 1000 + (face_em as i64) / 2) / (face_em as i64)).clamp(850, 1450)
            as i32
    };
    let upem = resolved_face.units_per_em().max(1) as i64;
    let face_cap_x1000 = resolved_face
        .os2
        .as_ref()
        .and_then(|o| o.cap_height)
        .filter(|&c| c > 0)
        .map(|c| ((c as i64) * 1000 / upem) as i32)
        .or_else(|| measure_glyf_ymax_x1000(resolved_face, 'H'))
        .unwrap_or(700);
    let face_xh_x1000 = resolved_face
        .os2
        .as_ref()
        .and_then(|o| o.x_height)
        .filter(|&x| x > 0)
        .map(|x| ((x as i64) * 1000 / upem) as i32)
        .or_else(|| measure_glyf_ymax_x1000(resolved_face, 'x'))
        .unwrap_or(500);
    let bold = resolved_face.is_bold();
    let optical_cap = if bold && font_size_pt > 12.5 && base == "helveticaneue" {
        1102
    } else {
        1065
    };
    let compute_optical = |target_cap: i32, target_xh: i32, target_em: i32| -> i32 {
        if bold && font_size_pt > 12.5 && face_cap_x1000 > 350 && face_cap_x1000 < target_cap {
            (((target_cap as i64) * 1000 + (face_cap_x1000 as i64) / 2) / (face_cap_x1000 as i64))
                .clamp(1000, optical_cap as i64) as i32
        } else if face_cap_x1000 > 350 && face_cap_x1000 < target_cap && face_xh_x1000 < target_xh {
            let by_cap = ((target_cap as i64) * 1000 + (face_cap_x1000 as i64) / 2)
                / (face_cap_x1000 as i64);
            let by_xh =
                ((target_xh as i64) * 1000 + (face_xh_x1000 as i64) / 2) / (face_xh_x1000 as i64);
            by_cap.min(by_xh).clamp(1000, optical_cap as i64) as i32
        } else if face_em > target_em + 10
            && (face_cap_x1000 >= target_cap || face_xh_x1000 >= target_xh)
        {
            let by_em = ((target_em as i64) * 1000 + (face_em as i64) / 2) / (face_em as i64);
            let by_xh =
                ((target_xh as i64) * 1000 + (face_xh_x1000 as i64) / 2) / (face_xh_x1000 as i64);
            by_em.min(by_xh).clamp(900, 965) as i32
        } else {
            1000
        }
    };

    if monospace || matches!(base, "menlo" | "monaco" | "consolas") {
        return Some(SubstituteFontMetrics {
            asc_ratio_x1000: 928,
            line_height_x1000: 1164,
            advance_scale_x1000: 1000,
            optical_scale_x1000: compute_optical(729, 547, 602),
            fixed_mono_em_x1000: Some(600),
            ascii_widths: None,
            ascii_upem: 1000,
        });
    }
    if matches!(base, "couriernew" | "couriernewps") {
        return Some(SubstituteFontMetrics {
            asc_ratio_x1000: 832,
            line_height_x1000: 1132,
            advance_scale_x1000: 1000,
            optical_scale_x1000: 1000,
            fixed_mono_em_x1000: Some(600),
            ascii_widths: None,
            ascii_upem: 1000,
        });
    }
    if base == "courier" {
        return Some(SubstituteFontMetrics {
            asc_ratio_x1000: 754,
            line_height_x1000: 1016,
            advance_scale_x1000: 1000,
            optical_scale_x1000: 1000,
            fixed_mono_em_x1000: Some(600),
            ascii_widths: None,
            ascii_upem: 1000,
        });
    }

    let (asc, lh, target_em, target_cap, target_xh, ascii_tbl): (
        i32,
        i32,
        i32,
        i32,
        i32,
        Option<&'static [u16; 95]>,
    ) = match base {
        "helveticaneue" => match explicit_wt {
            Some(ExplicitWeight::Medium) if !bold => (
                975,
                if font_size_pt <= 12.5 { 1126 } else { 1221 },
                502,
                714,
                517,
                Some(&HELVETICA_NEUE_MEDIUM_ASCII_W1000),
            ),
            Some(ExplicitWeight::Light | ExplicitWeight::Thin | ExplicitWeight::UltraLight)
                if !bold =>
            {
                (
                    967,
                    if font_size_pt <= 12.5 { 1100 } else { 1209 },
                    465,
                    714,
                    517,
                    Some(&HELVETICA_NEUE_LIGHT_ASCII_W1000),
                )
            }
            _ => (
                if bold && font_size_pt >= 26.0 {
                    1020
                } else if bold && font_size_pt > 12.5 {
                    1060
                } else if bold {
                    975
                } else if font_size_pt <= 12.5 {
                    912
                } else {
                    952
                },
                if font_size_pt <= 12.5 {
                    if bold {
                        1126
                    } else {
                        1100
                    }
                } else if bold && font_size_pt >= 24.0 {
                    1240
                } else if bold {
                    1221
                } else {
                    1193
                },
                if bold { 519 } else { 485 },
                714,
                517,
                Some(if bold {
                    &HELVETICA_NEUE_BOLD_ASCII_W1000
                } else {
                    &HELVETICA_NEUE_REG_ASCII_W1000
                }),
            ),
        },
        "helvetica" => (
            if font_size_pt >= 13.5 { 1020 } else { 770 },
            if font_size_pt >= 13.5 { 1219 } else { 1172 },
            if bold { 520 } else { 475 },
            718,
            if bold { 531 } else { 523 },
            Some(if bold {
                &HELVETICA_BOLD_ASCII_W2048
            } else {
                &HELVETICA_REG_ASCII_W2048
            }),
        ),
        "arial" => (
            905,
            1149,
            if bold { 520 } else { 475 },
            716,
            519,
            Some(if bold {
                &HELVETICA_BOLD_ASCII_W2048
            } else {
                &HELVETICA_REG_ASCII_W2048
            }),
        ),
        "arialunicodems" | "arialunicode" => (
            975,
            1260,
            if bold { 520 } else { 475 },
            716,
            519,
            Some(if bold {
                &HELVETICA_BOLD_ASCII_W2048
            } else {
                &HELVETICA_REG_ASCII_W2048
            }),
        ),
        "lucidagrande" => (
            980,
            1233,
            if bold { 555 } else { 529 },
            723,
            if bold { 536 } else { 530 },
            Some(if bold {
                &LUCIDA_GRANDE_BOLD_ASCII_W1000
            } else {
                &LUCIDA_GRANDE_REG_ASCII_W1000
            }),
        ),
        "times" | "timesnewroman" | "timesroman" | "timesnewromanps" => (
            891,
            1150,
            if bold { 450 } else { 432 },
            662,
            450,
            Some(if bold {
                &TIMES_BOLD_ASCII_W1000
            } else {
                &TIMES_REG_ASCII_W1000
            }),
        ),
        "georgia" => (
            916,
            1136,
            if bold { 568 } else { 485 },
            692,
            481,
            Some(if bold {
                &GEORGIA_BOLD_ASCII_W1000
            } else {
                &GEORGIA_REG_ASCII_W1000
            }),
        ),
        "applesdgothicneo" | "applegothic" | "nanumgothic" | "notosanscjkkr" | "malgungothic" => {
            (912, 1222, if bold { 495 } else { 458 }, 714, 520, None)
        }
        _ => return None,
    };

    let ascii_upem = if matches!(
        base,
        "helvetica" | "arial" | "arialunicodems" | "arialunicode"
    ) {
        2048
    } else {
        1000
    };
    Some(SubstituteFontMetrics {
        asc_ratio_x1000: asc,
        line_height_x1000: lh,
        advance_scale_x1000: compute_scale(target_em),
        optical_scale_x1000: compute_optical(target_cap, target_xh, target_em),
        fixed_mono_em_x1000: None,
        ascii_widths: ascii_tbl,
        ascii_upem,
    })
}

#[cfg(test)]
mod cow_tests {
    use super::*;

    #[test]
    fn font_registry_clone_is_arc_cow_and_isolates_mutations() {
        let base = FontRegistry::shared_system_defaults();
        let cloned = (*base).clone();
        assert!(
            Arc::ptr_eq(&base.inner, &cloned.inner),
            "cloning FontRegistry must share inner Arc in O(1)"
        );
        assert_eq!(base.allows_system_emoji(), cloned.allows_system_emoji());
        assert_eq!(base.face_count(), cloned.face_count());

        if cloned.face_count() > 0 {
            let mut mutated = cloned.clone();
            assert!(Arc::ptr_eq(&base.inner, &mutated.inner));
            mutated.add_alias("pgx2-cow-probe-alias", 0);
            assert!(
                !Arc::ptr_eq(&base.inner, &mutated.inner),
                "mutating a cloned FontRegistry must detach via Arc::make_mut"
            );
            assert!(mutated
                .inner
                .alias_to_face
                .contains_key("pgx2cowprobealias"));
            assert!(!base.inner.alias_to_face.contains_key("pgx2cowprobealias"));
        }
    }

    #[test]
    fn arial_unicode_substitute_metrics_and_hangul_advance_preserve_em_square() {
        let font_bytes = include_bytes!("../../../assets/fonts/LiberationSans-Regular.ttf");
        let face = FontFace::from_bytes(font_bytes, 0, &SecurityBudget::strict_default())
            .expect("bundled sans font");
        let sub = substitute_font_metrics("ArialUnicodeMS", &face, 10.0, false)
            .expect("ArialUnicodeMS substitute metrics");
        assert_eq!(sub.asc_ratio_x1000, 975);
        assert_eq!(sub.line_height_x1000, 1260);
        assert_eq!(sub.ascii_upem, 2048);

        let q10 = Q26Pt(10 * 64);
        let raw_hangul = Q26Pt(554);
        assert_eq!(
            sub.scale_char_advance_q26('한', raw_hangul, q10),
            raw_hangul,
            "Hangul must not be downscaled by Latin advance_scale_x1000"
        );
    }
}
