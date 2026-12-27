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
        let before = self.faces.len();
        let loaded = self.load_font_dir_raw(dir, budget);
        if self.faces.len() > before {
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
        reg.system_emoji_enabled = true;
        let mut env_dir_loaded = false;
        if let Ok(font_dir) = std::env::var("PGX2_FONT_DIR") {
            let dir_path = Path::new(&font_dir);
            if dir_path.is_dir() && reg.load_font_dir_raw(dir_path, budget) > 0 {
                env_dir_loaded = true;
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
        if env_dir_loaded {
            reg.register_fallback_style_aliases(0);
        }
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
            if self.load_font_dir_raw(&dir, budget) > 0 {
                break;
            }
        }
        if self.faces.len() > before {
            self.register_fallback_style_aliases(before);
        }
    }

    fn register_fallback_style_aliases(&mut self, start_idx: usize) {
        let mut reg_id = None;
        let mut bold_id = None;
        let mut italic_id = None;
        let mut bold_italic_id = None;
        for (offset, f) in self.faces[start_idx..].iter().enumerate() {
            let id = start_idx + offset;
            let is_fixed = f.post.as_ref().is_some_and(|p| p.is_fixed_pitch);
            if is_fixed {
                continue;
            }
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
        if reg_id.is_none() {
            for (offset, f) in self.faces[start_idx..].iter().enumerate() {
                if !f.is_bold() && !f.is_italic() {
                    reg_id = Some(start_idx + offset);
                    break;
                }
            }
        }
        if let Some(id) = reg_id {
            for alias in [
                "helveticaneue",
                "helvetica",
                "arial",
                "arialmt",
                "calibri",
                "sansserif",
                "lucidagrande",
                "timesnewromanpsmt",
                "georgia",
                "applesdgothicneoregular",
                "courier",
                "couriernewpsmt",
                "menloregular",
            ] {
                self.alias_to_face.entry(alias.to_string()).or_insert(id);
            }
        }
        if let Some(id) = bold_id.or(reg_id) {
            for alias in [
                "helveticaneuebold",
                "helveticabold",
                "arialbold",
                "arialboldmt",
                "calibribold",
                "lucidagrandebold",
                "timesnewromanpsboldmt",
                "georgiabold",
                "applesdgothicneobold",
                "courierbold",
                "couriernewpsboldmt",
                "menlobold",
            ] {
                self.alias_to_face.entry(alias.to_string()).or_insert(id);
            }
        }
        if let Some(id) = italic_id.or(reg_id) {
            for alias in [
                "helveticaneueitalic",
                "helveticaitalic",
                "helveticaoblique",
                "arialitalic",
                "calibriitalic",
                "timesnewromanpsitalicmt",
                "georgiaitalic",
                "courieroblique",
                "couriernewpsitalicmt",
            ] {
                self.alias_to_face.entry(alias.to_string()).or_insert(id);
            }
        }
        if let Some(id) = bold_italic_id.or(bold_id).or(italic_id).or(reg_id) {
            for alias in [
                "helveticaneuebolditalic",
                "helveticabolditalic",
                "helveticaboldoblique",
                "arialbolditalic",
                "calibribolditalic",
                "timesnewromanpsbolditalicmt",
                "georgiabolditalic",
                "courierboldoblique",
                "couriernewpsbolditalicmt",
            ] {
                self.alias_to_face.entry(alias.to_string()).or_insert(id);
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

const HELVETICA_NEUE_REG_ASCII_W1000: [u16; 95] = [
    278, 259, 426, 556, 556, 1000, 630, 278, 259, 259, 352, 600, 278, 389, 278, 333, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 278, 278, 600, 600, 600, 556, 800, 648, 685, 722, 704, 611,
    574, 759, 722, 259, 519, 667, 556, 871, 722, 760, 648, 760, 685, 648, 574, 722, 611, 926, 611,
    648, 611, 259, 333, 259, 600, 500, 222, 537, 593, 537, 593, 537, 296, 574, 556, 222, 222, 519,
    222, 853, 556, 574, 593, 593, 333, 500, 315, 556, 500, 758, 518, 500, 480, 333, 222, 333, 600,
];
const HELVETICA_NEUE_BOLD_ASCII_W1000: [u16; 95] = [
    278, 278, 463, 556, 556, 1000, 685, 278, 296, 296, 407, 600, 278, 407, 278, 371, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 278, 278, 600, 600, 600, 556, 800, 685, 704, 741, 741, 648,
    593, 759, 741, 295, 556, 722, 593, 907, 741, 778, 667, 778, 722, 649, 611, 741, 630, 944, 667,
    667, 648, 333, 371, 333, 600, 500, 259, 574, 611, 574, 611, 574, 333, 611, 593, 258, 278, 574,
    258, 906, 593, 611, 611, 611, 389, 537, 352, 593, 520, 814, 537, 519, 519, 333, 223, 333, 600,
];
const HELVETICA_REG_ASCII_W1000: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667,
    611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667,
    667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500,
    222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];
const HELVETICA_BOLD_ASCII_W1000: [u16; 95] = [
    278, 333, 474, 556, 556, 889, 722, 238, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 333, 333, 584, 584, 584, 611, 975, 722, 722, 722, 722, 667,
    611, 778, 722, 278, 556, 722, 611, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667,
    667, 611, 333, 278, 333, 584, 556, 333, 556, 611, 556, 611, 556, 333, 611, 611, 278, 278, 556,
    278, 889, 611, 611, 611, 611, 389, 556, 333, 611, 556, 778, 556, 556, 500, 389, 280, 389, 584,
];
const LUCIDA_GRANDE_REG_ASCII_W1000: [u16; 95] = [
    316, 316, 374, 632, 632, 668, 697, 229, 325, 325, 482, 795, 316, 579, 316, 524, 632, 632, 632,
    632, 632, 632, 632, 632, 632, 632, 316, 316, 795, 795, 795, 422, 858, 690, 575, 692, 749, 542,
    536, 723, 735, 288, 311, 653, 533, 861, 739, 777, 553, 777, 632, 539, 632, 693, 654, 855, 626,
    623, 604, 325, 524, 325, 632, 500, 614, 552, 629, 512, 629, 557, 368, 624, 621, 289, 304, 584,
    289, 934, 621, 614, 629, 629, 409, 510, 374, 621, 518, 771, 613, 522, 573, 325, 374, 325, 632,
];
const LUCIDA_GRANDE_BOLD_ASCII_W1000: [u16; 95] = [
    330, 313, 452, 660, 660, 783, 745, 247, 371, 371, 466, 795, 247, 639, 247, 565, 660, 660, 660,
    660, 660, 660, 660, 660, 660, 660, 247, 247, 795, 795, 795, 497, 858, 736, 630, 712, 793, 601,
    574, 746, 780, 332, 418, 710, 582, 908, 769, 823, 613, 824, 690, 571, 690, 736, 699, 904, 667,
    687, 645, 371, 565, 371, 660, 500, 639, 588, 663, 532, 663, 586, 415, 660, 657, 325, 333, 633,
    325, 970, 657, 639, 663, 663, 455, 565, 405, 657, 593, 863, 591, 583, 591, 371, 386, 371, 795,
];
const TIMES_REG_ASCII_W1000: [u16; 95] = [
    250, 333, 408, 500, 500, 833, 778, 180, 333, 333, 500, 564, 250, 333, 250, 278, 500, 500, 500,
    500, 500, 500, 500, 500, 500, 500, 278, 278, 564, 564, 564, 444, 921, 722, 667, 667, 722, 611,
    556, 722, 722, 333, 389, 722, 611, 889, 722, 722, 556, 722, 667, 556, 611, 722, 722, 944, 722,
    722, 611, 333, 278, 333, 469, 500, 333, 444, 500, 444, 500, 444, 333, 500, 500, 278, 278, 500,
    278, 778, 500, 500, 500, 500, 333, 389, 278, 500, 500, 722, 500, 500, 444, 480, 200, 480, 541,
];
const TIMES_BOLD_ASCII_W1000: [u16; 95] = [
    250, 333, 555, 500, 500, 1000, 833, 278, 333, 333, 500, 570, 250, 333, 250, 278, 500, 500, 500,
    500, 500, 500, 500, 500, 500, 500, 333, 333, 570, 570, 570, 500, 930, 722, 667, 722, 722, 667,
    611, 778, 778, 389, 500, 778, 667, 944, 722, 778, 611, 778, 722, 556, 667, 722, 722, 1000, 722,
    722, 667, 333, 278, 333, 581, 500, 333, 500, 556, 444, 556, 444, 333, 500, 556, 278, 333, 556,
    278, 833, 556, 500, 556, 556, 444, 389, 333, 556, 500, 722, 500, 500, 444, 394, 220, 394, 520,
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
                let w1000 = tbl[(code - 0x20) as usize] as i64;
                let v = ((font_size.0 as i64) * w1000 + 500) / 1000;
                return Q26Pt(v as i32);
            }
        }
        if code < 0x0250 {
            self.scale_advance_q26(orig_adv, font_size)
        } else {
            orig_adv
        }
    }

    #[inline]
    pub const fn outline_x_offset_q26(self, orig_adv: Q26Pt, scaled_adv: Q26Pt) -> i32 {
        let drawn_adv =
            (((orig_adv.0 as i64) * (self.optical_scale_x1000 as i64) + 500) / 1000) as i32;
        (scaled_adv.0 - drawn_adv) / 2
    }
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
        || fam.contains("malgun")
        || fam.contains("emoji")
        || fam.contains("geezapro")
        || fam.contains("applesymbols")
        || ps.contains("gothic")
        || ps.contains("hiragino")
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
                || face_fam.contains("hiragino")
                || face_ps.contains("gothic")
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
    if is_cjk_or_emoji_face(resolved_face) {
        return None;
    }
    let eff_req = if monospace && requested_family.is_empty() {
        "Menlo-Regular"
    } else if requested_family.is_empty() {
        "HelveticaNeue"
    } else {
        requested_family
    };
    let canon = canonical_font_key(eff_req);
    let base = strip_style_suffix(&canon);
    if face_matches_requested_family(base, resolved_face) {
        return None;
    }

    let face_em = measure_latin_sample_em_x1000(resolved_face);
    let compute_scale = |target_em: i32| -> i32 {
        (((target_em as i64) * 1000 + (face_em as i64) / 2) / (face_em as i64)).clamp(850, 1450)
            as i32
    };
    let face_cap_x1000 = resolved_face
        .os2
        .as_ref()
        .and_then(|o| o.cap_height)
        .filter(|&c| c > 0)
        .map(|c| ((c as i64) * 1000 / (resolved_face.units_per_em().max(1) as i64)) as i32)
        .unwrap_or(700);
    let compute_optical = |target_cap: i32| -> i32 {
        if face_cap_x1000 > 350 && face_cap_x1000 < target_cap {
            (((target_cap as i64) * 1000 + (face_cap_x1000 as i64) / 2) / (face_cap_x1000 as i64))
                .clamp(1000, 1065) as i32
        } else {
            1000
        }
    };

    if monospace || matches!(base, "menlo" | "monaco" | "consolas") {
        return Some(SubstituteFontMetrics {
            asc_ratio_x1000: 928,
            line_height_x1000: 1164,
            advance_scale_x1000: 1000,
            optical_scale_x1000: compute_optical(729),
            fixed_mono_em_x1000: Some(600),
            ascii_widths: None,
        });
    }
    if matches!(base, "courier" | "couriernew" | "couriernewps") {
        return Some(SubstituteFontMetrics {
            asc_ratio_x1000: 754,
            line_height_x1000: 1016,
            advance_scale_x1000: 1000,
            optical_scale_x1000: 1000,
            fixed_mono_em_x1000: Some(600),
            ascii_widths: None,
        });
    }

    let bold = resolved_face.is_bold();
    let (asc, lh, target_em, target_cap, ascii_tbl): (
        i32,
        i32,
        i32,
        i32,
        Option<&'static [u16; 95]>,
    ) = match base {
        "helveticaneue" => (
            if bold && font_size_pt > 12.5 {
                1004
            } else if bold {
                975
            } else {
                952
            },
            if font_size_pt <= 12.5 {
                if bold {
                    1126
                } else {
                    1100
                }
            } else if bold {
                1221
            } else {
                1193
            },
            if bold { 519 } else { 485 },
            714,
            Some(if bold {
                &HELVETICA_NEUE_BOLD_ASCII_W1000
            } else {
                &HELVETICA_NEUE_REG_ASCII_W1000
            }),
        ),
        "helvetica" | "arial" => (
            770,
            1172,
            if bold { 520 } else { 475 },
            718,
            Some(if bold {
                &HELVETICA_BOLD_ASCII_W1000
            } else {
                &HELVETICA_REG_ASCII_W1000
            }),
        ),
        "lucidagrande" => (
            967,
            1233,
            if bold { 555 } else { 529 },
            723,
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
            Some(if bold {
                &TIMES_BOLD_ASCII_W1000
            } else {
                &TIMES_REG_ASCII_W1000
            }),
        ),
        "georgia" => (917, 1136, if bold { 515 } else { 485 }, 693, None),
        "applesdgothicneo" | "applegothic" | "nanumgothic" | "notosanscjkkr" | "malgungothic" => {
            (900, 1200, if bold { 500 } else { 470 }, 714, None)
        }
        _ => return None,
    };

    Some(SubstituteFontMetrics {
        asc_ratio_x1000: asc,
        line_height_x1000: lh,
        advance_scale_x1000: compute_scale(target_em),
        optical_scale_x1000: compute_optical(target_cap),
        fixed_mono_em_x1000: None,
        ascii_widths: ascii_tbl,
    })
}
