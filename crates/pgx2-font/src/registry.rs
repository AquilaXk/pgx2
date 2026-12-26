#![forbid(unsafe_code)]

use crate::aat::{KernTable, MorxTable};
use crate::cff::CffFontMeta;
use crate::cmap::{GlyphMap, UvsLookup};
use crate::colr_cpal::{ColoredOutlineLayer, ColrTable, CpalTable, SbixGlyphBitmap, SbixTable};
use crate::gvar_subset::GvarTable;
use crate::metrics::{
    HeadTable, HheaTable, HmtxTable, MaxpTable, NameTable, Os2Table, PostTable, TrakTable,
    UnicodeRangeMask128, VheaTable, VmtxTable, VorgTable,
};
use crate::outline::{DesignGlyphOutline, GlyphOutline};
use crate::sfnt::{
    FontError, FontTableBitmask64, SfntDirectory, SfntFlavor, SfntTag, TtcDirectory,
};
use crate::truetype::{decode_truetype_glyph, LocaTable};
use crate::varfont::{AvarTable, FvarTable, HvarTable};
use pgx2_contracts::{fnv1a64_fingerprint, PointQ26, Q26Pt, SecurityBudget};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

static SHARED_SYSTEM_REGISTRY: OnceLock<Arc<FontRegistry>> = OnceLock::new();
static SHARED_EMOJI_FACE: OnceLock<Option<FontFace>> = OnceLock::new();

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
    active_norm_coords_q14: Vec<i16>,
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
                            let mut score = 0i32;
                            if !query_norm.is_empty() {
                                if ps == query_norm || full == query_norm {
                                    score += 1000;
                                } else if ps.contains(&query_norm) || full.contains(&query_norm) {
                                    score += 500;
                                } else if fam == query_norm {
                                    score += 300;
                                }
                            }
                            if sub == "regular" || sub == "roman" || sub == "book" {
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
            .and_then(|s| KernTable::parse(s).ok());
        let morx = directory
            .table_slice(&backing, SfntTag::MORX)
            .and_then(|s| MorxTable::parse(s, maxp.num_glyphs).ok());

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
        let delta = self
            .hvar
            .as_ref()
            .map(|hv| hv.advance_width_delta(gid, &self.active_norm_coords_q14))
            .unwrap_or(0);
        (base + delta).max(0)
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
        self.kern
            .as_ref()
            .map(|k| k.horizontal_kerning(left_gid, right_gid))
            .unwrap_or(0)
    }

    pub fn extract_design_outline(&self, glyph_id: u16) -> Result<DesignGlyphOutline, FontError> {
        if let (Some(loca), Some(glyf)) = (&self.loca, self.raw_table(SfntTag::GLYF)) {
            let mut outline = decode_truetype_glyph(glyf, loca, self.maxp.num_glyphs, glyph_id)?;
            if !self.active_norm_coords_q14.is_empty() {
                if let (Some(gv), Some(gv_raw)) = (&self.gvar, self.raw_table(SfntTag::GVAR)) {
                    gv.apply_variation_to_outline(
                        gv_raw,
                        glyph_id,
                        &self.active_norm_coords_q14,
                        &mut outline,
                    );
                }
            }
            return Ok(outline);
        }
        if let (Some(cff_meta), Some(cff_raw)) = (&self.cff_meta, self.raw_table(SfntTag::CFF)) {
            return cff_meta.decode_glyph_outline(cff_raw, glyph_id);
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
        let design = self.extract_design_outline(glyph_id)?;
        let shear_q16 = if synthetic_italic && !self.is_italic() {
            13_926
        } else {
            0
        };
        Ok(design.scale_to_page_q26(self.head.units_per_em, font_size, origin, shear_q16))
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

    #[inline]
    pub fn has_color_glyph(&self, glyph_id: u16) -> bool {
        if let (Some(colr), Some(_)) = (&self.colr, &self.cpal) {
            if colr.layers_for_glyph(glyph_id).is_some() {
                return true;
            }
        }
        self.sbix.is_some() && self.extract_sbix_bitmap(glyph_id, 64).is_some()
    }

    pub fn with_weight_variation(&self, target_weight: f32) -> Option<Self> {
        let fv = self.fvar.as_ref()?;
        let wght_tag = SfntTag::from_bytes(*b"wght");
        if !fv.axes.iter().any(|a| a.tag == wght_tag) {
            return None;
        }
        Some(self.with_variation_coords(&[(wght_tag, target_weight)]))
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
pub struct FontRegistry {
    faces: Vec<FontFace>,
    alias_to_face: BTreeMap<String, usize>,
    fallback_order: Vec<usize>,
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
        reg.system_emoji_enabled = true;
        if let Ok(font_dir) = std::env::var("PGX2_FONT_DIR") {
            let dir_path = Path::new(&font_dir);
            if dir_path.is_dir() {
                let _ = reg.load_font_dir(dir_path, budget);
            }
        }
        let candidates: &[(&str, &[&str])] = &[
            (
                "/System/Library/Fonts/HelveticaNeue.ttc",
                &[
                    "HelveticaNeue",
                    "HelveticaNeue-Bold",
                    "HelveticaNeue-Italic",
                    "HelveticaNeue-BoldItalic",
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
                &["AppleSDGothicNeo-Regular", "AppleSDGothicNeo-Bold"],
            ),
            (
                "/System/Library/Fonts/Hiragino Sans GB.ttc",
                &["HiraginoSansGB-W3", "HiraginoSansGB-W6"],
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
                "/System/Library/Fonts/Menlo.ttc",
                &["Menlo-Regular", "Menlo-Bold"],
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
            ("/System/Library/Fonts/Apple Symbols.ttf", &["AppleSymbols"]),
            ("/System/Library/Fonts/SFNS.ttf", &["SFNS"]),
            ("/System/Library/Fonts/GeezaPro.ttc", &["GeezaPro"]),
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

        for &(path_str, queries) in candidates {
            let p = Path::new(path_str);
            if !p.exists() {
                continue;
            }
            if let Ok(bytes) = fs::read(p).map(Arc::new) {
                for &q in queries {
                    if let Ok(face) = FontFace::from_arc_matching(Arc::clone(&bytes), q, budget) {
                        if let Some(var_bold) = face.with_weight_variation(700.0) {
                            let id_reg = reg.register_face(face);
                            let id_bld = reg.register_face(var_bold);
                            reg.add_alias("sfnsbold", id_bld);
                            let _ = id_reg;
                        } else {
                            reg.register_face(face);
                        }
                    }
                }
            }
        }
        reg.load_bundled_fallback_fonts(budget);
        reg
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
        let before = self.faces.len();
        for dir in dirs {
            if self.load_font_dir(&dir, budget) > 0 {
                break;
            }
        }
        if self.faces.len() > before {
            let mut reg_id = None;
            let mut bold_id = None;
            let mut italic_id = None;
            let mut bold_italic_id = None;
            for (offset, f) in self.faces[before..].iter().enumerate() {
                let id = before + offset;
                match (f.is_bold(), f.is_italic()) {
                    (false, false) => {
                        if reg_id.is_none() {
                            reg_id = Some(id);
                        }
                    }
                    (true, false) => {
                        if bold_id.is_none() {
                            bold_id = Some(id);
                        }
                    }
                    (false, true) => {
                        if italic_id.is_none() {
                            italic_id = Some(id);
                        }
                    }
                    (true, true) => {
                        if bold_italic_id.is_none() {
                            bold_italic_id = Some(id);
                        }
                    }
                }
            }
            if let Some(id) = reg_id {
                for alias in [
                    "helveticaneue",
                    "helvetica",
                    "arial",
                    "calibri",
                    "sansserif",
                ] {
                    self.alias_to_face.entry(alias.to_string()).or_insert(id);
                }
            }
            if let Some(id) = bold_id {
                for alias in [
                    "helveticaneuebold",
                    "helveticabold",
                    "arialbold",
                    "calibribold",
                ] {
                    self.alias_to_face.entry(alias.to_string()).or_insert(id);
                }
            }
            if let Some(id) = italic_id {
                for alias in [
                    "helveticaneueitalic",
                    "helveticaitalic",
                    "arialitalic",
                    "calibriitalic",
                ] {
                    self.alias_to_face.entry(alias.to_string()).or_insert(id);
                }
            }
            if let Some(id) = bold_italic_id {
                for alias in [
                    "helveticaneuebolditalic",
                    "helveticabolditalic",
                    "arialbolditalic",
                    "calibribolditalic",
                ] {
                    self.alias_to_face.entry(alias.to_string()).or_insert(id);
                }
            }
        }
    }

    pub fn register_face(&mut self, face: FontFace) -> usize {
        if let Some(existing) = self
            .faces
            .iter()
            .position(|f| f.fingerprint == face.fingerprint)
        {
            return existing;
        }
        let id = self.faces.len();
        let ps = canonical_font_key(&face.names.postscript_name);
        let fam = canonical_font_key(face.names.effective_family());
        let full = canonical_font_key(&face.names.full_name);

        for key in [ps, fam.clone(), full] {
            if !key.is_empty() {
                self.alias_to_face.entry(key).or_insert(id);
            }
        }
        if face.is_bold() && face.is_italic() && !fam.is_empty() {
            self.alias_to_face
                .entry(format!("{}bolditalic", fam))
                .or_insert(id);
        } else if face.is_bold() && !fam.is_empty() {
            self.alias_to_face
                .entry(format!("{}bold", fam))
                .or_insert(id);
        } else if face.is_italic() && !fam.is_empty() {
            self.alias_to_face
                .entry(format!("{}italic", fam))
                .or_insert(id);
        }
        self.fallback_order.push(id);
        self.faces.push(face);
        id
    }

    pub fn add_alias(&mut self, alias_name: &str, face_id: usize) {
        if face_id < self.faces.len() {
            self.alias_to_face
                .insert(canonical_font_key(alias_name), face_id);
        }
    }

    #[inline]
    pub fn face(&self, face_id: usize) -> Option<&FontFace> {
        self.faces.get(face_id)
    }

    #[inline]
    pub fn face_count(&self) -> usize {
        self.faces.len()
    }

    pub fn resolve_font_style(
        &self,
        pages_font_name: &str,
        bold: bool,
        italic: bool,
        monospace: bool,
    ) -> Option<(usize, &FontFace)> {
        if self.faces.is_empty() {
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
        let mapped = map_pages_postscript_alias_styled(&key, bold, italic, monospace);
        for candidate in [mapped.as_str(), key.as_str()] {
            if candidate.is_empty() {
                continue;
            }
            if let Some(&id) = self.alias_to_face.get(candidate) {
                return Some((id, &self.faces[id]));
            }
        }
        let base_family = strip_style_suffix(&key);
        let mut best: Option<(i32, usize)> = None;
        for (id, face) in self.faces.iter().enumerate() {
            let ps = canonical_font_key(&face.names.postscript_name);
            let fam = canonical_font_key(face.names.effective_family());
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
            if face.is_bold() == bold {
                score += 50;
            }
            if face.is_italic() == italic {
                score += 35;
            }
            if best.is_none_or(|(bs, _)| score > bs) {
                best = Some((score, id));
            }
        }
        best.map(|(_, id)| (id, &self.faces[id]))
            .or_else(|| self.faces.first().map(|f| (0, f)))
    }

    pub fn resolve_pages_font(
        &self,
        pages_font_name: &str,
        bold: bool,
    ) -> Option<(usize, &FontFace)> {
        let key = canonical_font_key(pages_font_name);
        let mapped = map_pages_postscript_alias(&key, bold);
        for candidate in [mapped.as_str(), key.as_str()] {
            if candidate.is_empty() {
                continue;
            }
            if let Some(&id) = self.alias_to_face.get(candidate) {
                return Some((id, &self.faces[id]));
            }
            if let Some((id, face)) = self.faces.iter().enumerate().find(|(_, f)| {
                canonical_font_key(&f.names.postscript_name).contains(candidate)
                    || canonical_font_key(f.names.effective_family()).contains(candidate)
            }) {
                if !bold || face.is_bold() {
                    return Some((id, face));
                }
                return Some((id, face));
            }
        }
        if bold {
            if let Some((id, f)) = self.faces.iter().enumerate().find(|(_, f)| f.is_bold()) {
                return Some((id, f));
            }
        }
        self.faces.first().map(|f| (0, f))
    }

    pub fn resolve_char_fallback(&self, primary_face_id: usize, ch: char) -> Option<(usize, u16)> {
        if let Some(primary) = self.faces.get(primary_face_id) {
            let gid = primary.glyph_id(ch);
            if gid != 0 {
                return Some((primary_face_id, gid));
            }
        }
        let _group = FallbackScriptGroup::classify_char(ch);
        let bit_opt = UnicodeRangeMask128::os2_bit_for_codepoint(ch as u32);
        for &fid in &self.fallback_order {
            if fid == primary_face_id {
                continue;
            }
            let face = &self.faces[fid];
            if let (Some(bit), Some(os2)) = (bit_opt, &face.os2) {
                if (os2.unicode_range.low_64 != 0 || os2.unicode_range.high_64 != 0)
                    && !os2.unicode_range.has_bit(bit)
                {
                    let gid = face.glyph_id(ch);
                    if gid != 0 {
                        return Some((fid, gid));
                    }
                    continue;
                }
            }
            let gid = face.glyph_id(ch);
            if gid != 0 {
                return Some((fid, gid));
            }
        }
        None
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
        let candidates: &[(&str, &str)] = &[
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
        Self::discover_first_face(candidates, false, budget)
    }

    /// Finds the first installed bold system face from the default Unicode fallback families.
    ///
    /// Only faces flagged bold are returned, so a regular member of a collection never stands
    /// in for the bold weight.
    pub fn discover_default_unicode_bold_face(budget: &SecurityBudget) -> Option<FontFace> {
        if budget.validate().is_err() {
            return None;
        }
        let candidates: &[(&str, &str)] = &[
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
        Self::discover_first_face(candidates, true, budget)
    }

    fn discover_first_face(
        candidates: &[(&str, &str)],
        require_bold: bool,
        budget: &SecurityBudget,
    ) -> Option<FontFace> {
        for &(path_str, query) in candidates {
            let p = Path::new(path_str);
            if !p.exists() {
                continue;
            }
            let Ok(bytes) = fs::read(p).map(Arc::new) else {
                continue;
            };
            let face = if require_bold {
                FontFace::from_arc_matching(bytes, query, budget)
                    .ok()
                    .filter(FontFace::is_bold)
            } else {
                FontFace::from_arc_matching(Arc::clone(&bytes), query, budget)
                    .or_else(|_| FontFace::from_arc(bytes, 0, budget))
                    .ok()
            };
            if face.is_some() {
                return face;
            }
        }
        None
    }

    pub fn discover_system_font_paths() -> Vec<PathBuf> {
        let candidates = [
            "/System/Library/Fonts/AppleSDGothicNeo.ttc",
            "/System/Library/Fonts/Helvetica.ttc",
            "/System/Library/Fonts/Menlo.ttc",
            "/System/Library/Fonts/GeezaPro.ttc",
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

fn strip_style_suffix(canon: &str) -> &str {
    for suf in [
        "bolditalic",
        "boldoblique",
        "italic",
        "oblique",
        "bold",
        "regular",
        "roman",
        "light",
        "medium",
        "semibold",
        "psmt",
        "mt",
    ] {
        if let Some(prefix) = canon.strip_suffix(suf) {
            if !prefix.is_empty() {
                return prefix;
            }
        }
    }
    canon
}

fn map_pages_postscript_alias_styled(
    canon: &str,
    bold: bool,
    italic: bool,
    monospace: bool,
) -> String {
    let base = strip_style_suffix(canon);
    if base == "courier" {
        return match (bold, italic) {
            (true, true) => "courierboldoblique".to_string(),
            (true, false) => "courierbold".to_string(),
            (false, true) => "courieroblique".to_string(),
            (false, false) => "courier".to_string(),
        };
    }
    if base == "couriernew" || base == "couriernewps" {
        return match (bold, italic) {
            (true, true) => "couriernewpsbolditalicmt".to_string(),
            (true, false) => "couriernewpsboldmt".to_string(),
            (false, true) => "couriernewpsitalicmt".to_string(),
            (false, false) => "couriernewpsmt".to_string(),
        };
    }
    if monospace || matches!(base, "menlo" | "monaco" | "consolas") {
        return if bold {
            "menlobold".to_string()
        } else {
            "menloregular".to_string()
        };
    }
    match base {
        "helveticaneue" => match (bold, italic) {
            (true, true) => "helveticaneuebolditalic".to_string(),
            (true, false) => "helveticaneuebold".to_string(),
            (false, true) => "helveticaneueitalic".to_string(),
            (false, false) => "helveticaneue".to_string(),
        },
        "helvetica" => match (bold, italic) {
            (true, true) => "helveticaboldoblique".to_string(),
            (true, false) => "helveticabold".to_string(),
            (false, true) => "helveticaoblique".to_string(),
            (false, false) => "helvetica".to_string(),
        },
        "times" | "timesnewroman" | "timesroman" => match (bold, italic) {
            (true, true) => "timesnewromanpsbolditalicmt".to_string(),
            (true, false) => "timesnewromanpsboldmt".to_string(),
            (false, true) => "timesnewromanpsitalicmt".to_string(),
            (false, false) => "timesnewromanpsmt".to_string(),
        },
        "arial" => match (bold, italic) {
            (true, _) => "arialboldmt".to_string(),
            (false, _) => "arialmt".to_string(),
        },
        "applesdgothicneo" | "applegothic" | "nanumgothic" | "notosanscjkkr" | "malgungothic" => {
            if bold {
                "applesdgothicneobold".to_string()
            } else {
                "applesdgothicneoregular".to_string()
            }
        }
        _ => map_pages_postscript_alias(canon, bold),
    }
}

fn map_pages_postscript_alias(canon: &str, bold: bool) -> String {
    match canon {
        "helvetica" | "helveticaneue" => {
            if bold {
                "helveticabold".to_string()
            } else {
                "helvetica".to_string()
            }
        }
        "times" | "timesroman" | "timesnewroman" | "timesnewromanpsmt" => {
            "timesnewromanpsmt".to_string()
        }
        "arial" | "arialmt" => "arialmt".to_string(),
        "applesdgothicneo"
        | "applesdgothicneoregular"
        | "applegothic"
        | "nanumgothic"
        | "notosanscjkkr"
        | "malgungothic" => {
            if bold {
                "applesdgothicneobold".to_string()
            } else {
                "applesdgothicneoregular".to_string()
            }
        }
        "courier" => {
            if bold {
                "courierbold".to_string()
            } else {
                "courier".to_string()
            }
        }
        "couriernew" | "couriernewpsmt" => {
            if bold {
                "couriernewpsboldmt".to_string()
            } else {
                "couriernewpsmt".to_string()
            }
        }
        "menlo" | "monaco" => "menloregular".to_string(),
        _ => {
            if bold && !canon.ends_with("bold") {
                format!("{}bold", canon)
            } else {
                canon.to_string()
            }
        }
    }
}
