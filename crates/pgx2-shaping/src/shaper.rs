#![forbid(unsafe_code)]

use crate::bidi::{bidi_mirror_char, BidiParagraph, ParagraphDirection};
use crate::complex_scripts::{
    compose_nfd_with_filter_preserving_utf16, compute_cjk_optical_spacings_q26,
    CjkOpticalSpacingConfig,
};
use crate::gpos::{apply_gpos_table_detailed, GlyphPosAdjust, GposApplyOutcome};
use crate::gsub::{apply_gsub_table_returning_active_count, ShapingSlot};
use crate::otl_common::{GdefTable, GlyphClass};
use crate::unicode_props::{
    arabic_lam_alef_ligature, arabic_presentation_form, compute_arabic_joining_forms,
    is_unicode_combining_mark, resolve_script_runs, ArabicPositionalForm, Script,
};
use pgx2_contracts::{fnv1a64_fingerprint, PointQ26, Q26Pt, SecurityBudget};
use pgx2_font::{FontFace, FontRegistry, FontTableBitmask64, SfntTag};
use std::collections::BTreeMap;

const WORD_CACHE_SLOTS: usize = 2048;

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct OpenTypeFeatureSet {
    pub mask_u64: u64,
    pub extra_tags: Vec<SfntTag>,
}

impl Default for OpenTypeFeatureSet {
    fn default() -> Self {
        Self::standard_horizontal()
    }
}

impl OpenTypeFeatureSet {
    pub const BIT_CCMP: u32 = 0;
    pub const BIT_LOCL: u32 = 1;
    pub const BIT_RLIG: u32 = 2;
    pub const BIT_LIGA: u32 = 3;
    pub const BIT_CLIG: u32 = 4;
    pub const BIT_CALT: u32 = 5;
    pub const BIT_DLIG: u32 = 6;
    pub const BIT_KERN: u32 = 7;
    pub const BIT_MARK: u32 = 8;
    pub const BIT_MKMK: u32 = 9;
    pub const BIT_CURS: u32 = 10;
    pub const BIT_SMCP: u32 = 11;
    pub const BIT_C2SC: u32 = 12;
    pub const BIT_LNUM: u32 = 13;
    pub const BIT_ONUM: u32 = 14;
    pub const BIT_PNUM: u32 = 15;
    pub const BIT_TNUM: u32 = 16;
    pub const BIT_FRAC: u32 = 17;
    pub const BIT_SUPS: u32 = 18;
    pub const BIT_SUBS: u32 = 19;
    pub const BIT_ZERO: u32 = 20;
    pub const BIT_VERT: u32 = 21;
    pub const BIT_VRT2: u32 = 22;
    pub const BIT_VKNA: u32 = 23;
    pub const BIT_ISOL: u32 = 24;
    pub const BIT_INIT: u32 = 25;
    pub const BIT_MEDI: u32 = 26;
    pub const BIT_FINA: u32 = 27;
    pub const BIT_LJMO: u32 = 28;
    pub const BIT_VJMO: u32 = 29;
    pub const BIT_TJMO: u32 = 30;
    pub const BIT_HALT: u32 = 31;

    pub const fn standard_horizontal() -> Self {
        let mask = (1u64 << Self::BIT_CCMP)
            | (1u64 << Self::BIT_LOCL)
            | (1u64 << Self::BIT_RLIG)
            | (1u64 << Self::BIT_LIGA)
            | (1u64 << Self::BIT_CLIG)
            | (1u64 << Self::BIT_CALT)
            | (1u64 << Self::BIT_KERN)
            | (1u64 << Self::BIT_MARK)
            | (1u64 << Self::BIT_MKMK)
            | (1u64 << Self::BIT_CURS)
            | (1u64 << Self::BIT_ISOL)
            | (1u64 << Self::BIT_INIT)
            | (1u64 << Self::BIT_MEDI)
            | (1u64 << Self::BIT_FINA)
            | (1u64 << Self::BIT_LJMO)
            | (1u64 << Self::BIT_VJMO)
            | (1u64 << Self::BIT_TJMO)
            | (1u64 << Self::BIT_HALT);
        Self {
            mask_u64: mask,
            extra_tags: Vec::new(),
        }
    }

    pub const fn standard_vertical() -> Self {
        let mut s = Self::standard_horizontal();
        s.mask_u64 |=
            (1u64 << Self::BIT_VERT) | (1u64 << Self::BIT_VRT2) | (1u64 << Self::BIT_VKNA);
        s
    }

    #[inline]
    pub const fn has_bit(&self, bit: u32) -> bool {
        (self.mask_u64 & (1u64 << bit)) != 0
    }

    pub fn set_bit(&mut self, bit: u32, enabled: bool) {
        if enabled {
            self.mask_u64 |= 1u64 << bit;
        } else {
            self.mask_u64 &= !(1u64 << bit);
        }
    }

    pub fn enable_tag(&mut self, tag: SfntTag) {
        if let Some(bit) = Self::bit_for_tag(tag) {
            self.set_bit(bit, true);
        } else if !self.extra_tags.contains(&tag) {
            self.extra_tags.push(tag);
        }
    }

    pub fn disable_tag(&mut self, tag: SfntTag) {
        if let Some(bit) = Self::bit_for_tag(tag) {
            self.set_bit(bit, false);
        } else {
            self.extra_tags.retain(|&t| t != tag);
        }
    }

    pub const fn bit_for_tag(tag: SfntTag) -> Option<u32> {
        match &tag.to_bytes() {
            b"ccmp" => Some(Self::BIT_CCMP),
            b"locl" => Some(Self::BIT_LOCL),
            b"rlig" => Some(Self::BIT_RLIG),
            b"liga" => Some(Self::BIT_LIGA),
            b"clig" => Some(Self::BIT_CLIG),
            b"calt" => Some(Self::BIT_CALT),
            b"dlig" => Some(Self::BIT_DLIG),
            b"kern" => Some(Self::BIT_KERN),
            b"mark" => Some(Self::BIT_MARK),
            b"mkmk" => Some(Self::BIT_MKMK),
            b"curs" => Some(Self::BIT_CURS),
            b"smcp" => Some(Self::BIT_SMCP),
            b"c2sc" => Some(Self::BIT_C2SC),
            b"lnum" => Some(Self::BIT_LNUM),
            b"onum" => Some(Self::BIT_ONUM),
            b"pnum" => Some(Self::BIT_PNUM),
            b"tnum" => Some(Self::BIT_TNUM),
            b"frac" => Some(Self::BIT_FRAC),
            b"sups" => Some(Self::BIT_SUPS),
            b"subs" => Some(Self::BIT_SUBS),
            b"zero" => Some(Self::BIT_ZERO),
            b"vert" => Some(Self::BIT_VERT),
            b"vrt2" => Some(Self::BIT_VRT2),
            b"vkna" => Some(Self::BIT_VKNA),
            b"isol" => Some(Self::BIT_ISOL),
            b"init" => Some(Self::BIT_INIT),
            b"medi" => Some(Self::BIT_MEDI),
            b"fina" => Some(Self::BIT_FINA),
            b"ljmo" => Some(Self::BIT_LJMO),
            b"vjmo" => Some(Self::BIT_VJMO),
            b"tjmo" => Some(Self::BIT_TJMO),
            b"halt" => Some(Self::BIT_HALT),
            _ => None,
        }
    }

    pub fn gsub_tags_for_script(&self, script: Script) -> Vec<SfntTag> {
        let mut tags = Vec::with_capacity(14);
        let candidates: &[(u32, [u8; 4])] = &[
            (Self::BIT_LOCL, *b"locl"),
            (Self::BIT_CCMP, *b"ccmp"),
            (Self::BIT_LJMO, *b"ljmo"),
            (Self::BIT_VJMO, *b"vjmo"),
            (Self::BIT_TJMO, *b"tjmo"),
            (Self::BIT_ISOL, *b"isol"),
            (Self::BIT_INIT, *b"init"),
            (Self::BIT_MEDI, *b"medi"),
            (Self::BIT_FINA, *b"fina"),
            (Self::BIT_RLIG, *b"rlig"),
            (Self::BIT_CALT, *b"calt"),
            (Self::BIT_CLIG, *b"clig"),
            (Self::BIT_LIGA, *b"liga"),
            (Self::BIT_DLIG, *b"dlig"),
            (Self::BIT_SMCP, *b"smcp"),
            (Self::BIT_C2SC, *b"c2sc"),
            (Self::BIT_LNUM, *b"lnum"),
            (Self::BIT_ONUM, *b"onum"),
            (Self::BIT_PNUM, *b"pnum"),
            (Self::BIT_TNUM, *b"tnum"),
            (Self::BIT_FRAC, *b"frac"),
            (Self::BIT_SUPS, *b"sups"),
            (Self::BIT_SUBS, *b"subs"),
            (Self::BIT_ZERO, *b"zero"),
            (Self::BIT_VRT2, *b"vrt2"),
            (Self::BIT_VERT, *b"vert"),
            (Self::BIT_VKNA, *b"vkna"),
        ];
        for &(bit, bytes) in candidates {
            if !self.has_bit(bit) {
                continue;
            }
            if matches!(
                bit,
                Self::BIT_ISOL | Self::BIT_INIT | Self::BIT_MEDI | Self::BIT_FINA
            ) && !script.is_complex_joining()
            {
                continue;
            }
            if matches!(bit, Self::BIT_LJMO | Self::BIT_VJMO | Self::BIT_TJMO)
                && script != Script::Hangul
            {
                continue;
            }
            tags.push(SfntTag::from_bytes(bytes));
        }
        tags.extend_from_slice(&self.extra_tags);
        tags
    }

    pub fn gpos_tags(&self) -> Vec<SfntTag> {
        let mut tags = Vec::with_capacity(6);
        for &(bit, bytes) in &[
            (Self::BIT_CURS, *b"curs"),
            (Self::BIT_KERN, *b"kern"),
            (Self::BIT_MARK, *b"mark"),
            (Self::BIT_MKMK, *b"mkmk"),
            (Self::BIT_HALT, *b"halt"),
        ] {
            if self.has_bit(bit) {
                tags.push(SfntTag::from_bytes(bytes));
            }
        }
        tags.extend_from_slice(&self.extra_tags);
        tags
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct ShapedGlyph {
    pub face_id: usize,
    pub glyph_id: u16,
    pub cluster_utf16: u32,
    pub cluster_utf16_len: u16,
    pub x_advance: Q26Pt,
    pub y_advance: Q26Pt,
    pub x_offset: Q26Pt,
    pub y_offset: Q26Pt,
    pub bidi_level: u8,
    pub is_ligature: bool,
    pub is_mark: bool,
}

impl ShapedGlyph {
    /// Constructs a horizontal shaped glyph at zero offset with single UTF-16 cluster length.
    pub const fn new(face_id: usize, glyph_id: u16, cluster_utf16: u32, x_advance: Q26Pt) -> Self {
        Self {
            face_id,
            glyph_id,
            cluster_utf16,
            cluster_utf16_len: 1,
            x_advance,
            y_advance: Q26Pt::ZERO,
            x_offset: Q26Pt::ZERO,
            y_offset: Q26Pt::ZERO,
            bidi_level: 0,
            is_ligature: false,
            is_mark: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ShapedLine {
    pub glyphs: Vec<ShapedGlyph>,
    pub total_advance: Q26Pt,
    pub base_bidi_level: u8,
    pub word_cache_hits: usize,
    pub word_cache_misses: usize,
    pub pruned_table_checks: usize,
}

impl ShapedLine {
    pub fn shift_clusters_signed(&mut self, delta: i64) {
        if delta == 0 {
            return;
        }
        for g in &mut self.glyphs {
            g.cluster_utf16 = ((g.cluster_utf16 as i64) + delta).max(0) as u32;
        }
    }

    pub fn caret_x_for_utf16(&self, target_utf16: u32) -> Q26Pt {
        let mut pen_x = 0i32;
        for g in &self.glyphs {
            if g.is_mark {
                continue;
            }
            let c_start = g.cluster_utf16;
            let c_end = c_start.saturating_add(g.cluster_utf16_len.max(1) as u32);
            if target_utf16 >= c_start && target_utf16 < c_end {
                let rel = (target_utf16 - c_start) as i32;
                let span = (g.cluster_utf16_len.max(1)) as i32;
                let frac = (g.x_advance.0 * rel) / span;
                if (g.bidi_level & 1) == 1 {
                    return Q26Pt(pen_x + g.x_advance.0 - frac);
                } else {
                    return Q26Pt(pen_x + frac);
                }
            }
            pen_x += g.x_advance.0;
        }
        Q26Pt(pen_x)
    }

    pub fn hit_test_utf16_at_x(&self, x: Q26Pt) -> u32 {
        if self.glyphs.is_empty() {
            return 0;
        }
        if x.0 <= 0 {
            return self.glyphs[0].cluster_utf16;
        }
        let mut pen_x = 0i32;
        let mut last_end = 0u32;
        for g in &self.glyphs {
            if g.is_mark {
                continue;
            }
            let next_x = pen_x + g.x_advance.0;
            last_end = last_end.max(g.cluster_utf16 + (g.cluster_utf16_len as u32));
            if x.0 >= pen_x && x.0 <= next_x {
                let span_u16 = (g.cluster_utf16_len.max(1)) as i32;
                let adv = g.x_advance.0.max(1);
                let local_x = x.0 - pen_x;
                let step = if (g.bidi_level & 1) == 1 {
                    ((adv - local_x) * span_u16 + adv / 2) / adv
                } else {
                    (local_x * span_u16 + adv / 2) / adv
                };
                return g.cluster_utf16 + (step.clamp(0, span_u16) as u32);
            }
            pen_x = next_x;
        }
        last_end
    }

    pub fn render_svg_vector_paths(
        &self,
        face: &FontFace,
        font_size: Q26Pt,
        origin: PointQ26,
        dpi: u32,
        fill_hex: &str,
    ) -> String {
        let mut out = String::with_capacity(self.glyphs.len() * 64);
        let mut pen_x = origin.x.0;
        let mut pen_y = origin.y.0;
        for g in &self.glyphs {
            let gx = Q26Pt(pen_x + g.x_offset.0);
            let gy = Q26Pt(pen_y - g.y_offset.0);
            if let Ok(outline) =
                face.extract_scaled_outline(g.glyph_id, font_size, PointQ26::new(gx, gy), false)
            {
                let d = outline.to_svg_path_d(dpi);
                if !d.is_empty() {
                    out.push_str(&format!("  <path d=\"{}\" fill=\"{}\"/>\n", d, fill_hex));
                }
            }
            pen_x += g.x_advance.0;
            pen_y -= g.y_advance.0;
        }
        out
    }
}

#[derive(Debug, Clone)]
struct WordCacheEntry {
    key: u64,
    glyphs: Vec<ShapedGlyph>,
}

#[derive(Debug, Clone)]
pub struct ShapingWordCache {
    slots: Vec<Option<WordCacheEntry>>,
    gdef_by_font: BTreeMap<u64, Option<GdefTable>>,
    pub hits: usize,
    pub misses: usize,
}

impl Default for ShapingWordCache {
    fn default() -> Self {
        Self::new()
    }
}

impl ShapingWordCache {
    pub fn new() -> Self {
        Self {
            slots: vec![None; WORD_CACHE_SLOTS],
            gdef_by_font: BTreeMap::new(),
            hits: 0,
            misses: 0,
        }
    }

    pub fn clear(&mut self) {
        self.slots.fill(None);
        self.hits = 0;
        self.misses = 0;
    }

    pub fn gdef_for_face(&mut self, face: &FontFace) -> Option<&GdefTable> {
        if !face.table_mask().has(SfntTag::GDEF) {
            return None;
        }
        let fp = face.fingerprint;
        self.gdef_by_font
            .entry(fp)
            .or_insert_with(|| face.raw_table(SfntTag::GDEF).and_then(GdefTable::parse))
            .as_ref()
    }

    fn lookup(&mut self, key: u64, base_utf16: u32) -> Option<Vec<ShapedGlyph>> {
        let idx = (key as usize) & (WORD_CACHE_SLOTS - 1);
        let entry = self.slots[idx].as_ref()?;
        if entry.key != key {
            return None;
        }
        self.hits += 1;
        let mut out = entry.glyphs.clone();
        for g in &mut out {
            g.cluster_utf16 = g.cluster_utf16.saturating_add(base_utf16);
        }
        Some(out)
    }

    fn insert(&mut self, key: u64, base_utf16: u32, glyphs: &[ShapedGlyph]) {
        self.misses += 1;
        let idx = (key as usize) & (WORD_CACHE_SLOTS - 1);
        let mut normalized = glyphs.to_vec();
        for g in &mut normalized {
            g.cluster_utf16 = g.cluster_utf16.saturating_sub(base_utf16);
        }
        self.slots[idx] = Some(WordCacheEntry {
            key,
            glyphs: normalized,
        });
    }
}

pub struct TextShaper;

impl TextShaper {
    pub fn shape_line_single_face(
        text: &str,
        base_utf16: u32,
        face: &FontFace,
        font_size: Q26Pt,
        features: &OpenTypeFeatureSet,
        dir: ParagraphDirection,
        cache: &mut ShapingWordCache,
    ) -> ShapedLine {
        Self::shape_line_internal(
            text, base_utf16, face, None, 0, font_size, features, dir, cache,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn shape_line_with_registry(
        text: &str,
        base_utf16: u32,
        registry: &FontRegistry,
        primary_face_id: usize,
        font_size: Q26Pt,
        features: &OpenTypeFeatureSet,
        dir: ParagraphDirection,
        cache: &mut ShapingWordCache,
    ) -> Option<ShapedLine> {
        let primary = registry.face(primary_face_id)?;
        Some(Self::shape_line_internal(
            text,
            base_utf16,
            primary,
            Some(registry),
            primary_face_id,
            font_size,
            features,
            dir,
            cache,
        ))
    }

    #[allow(clippy::too_many_arguments)]
    fn shape_line_internal(
        text: &str,
        base_utf16: u32,
        primary_face: &FontFace,
        registry_opt: Option<&FontRegistry>,
        primary_face_id: usize,
        font_size: Q26Pt,
        features: &OpenTypeFeatureSet,
        dir: ParagraphDirection,
        cache: &mut ShapingWordCache,
    ) -> ShapedLine {
        if text.is_empty() {
            return ShapedLine::default();
        }
        let norm = compose_nfd_with_filter_preserving_utf16(text, base_utf16, |c| {
            primary_face.glyph_id(c) != 0
        });
        let chars: Vec<char> = norm.normalized.chars().collect();
        let char_u16_spans = norm.char_to_source_utf16;

        let bidi = BidiParagraph::analyze(&chars, dir);
        let scripts = resolve_script_runs(&chars);
        let visual_bidi_runs = bidi.visual_runs(0, chars.len());

        let hits_before = cache.hits;
        let misses_before = cache.misses;
        let mut pruned_checks = 0usize;
        let mut out_glyphs: Vec<ShapedGlyph> = Vec::with_capacity(chars.len());

        for vrun in &visual_bidi_runs {
            let is_rtl = vrun.is_rtl();
            let mut sub_runs: Vec<(usize, usize, Script, usize)> = Vec::new();
            for idx in vrun.logical_start..vrun.logical_end {
                let sc = scripts[idx];
                let ch = chars[idx];
                let resolved_face_id = if let Some(reg) = registry_opt {
                    if let Some(last) = sub_runs.last() {
                        if last.2 == sc
                            && (is_shaping_joiner_control(ch)
                                || is_variation_selector(ch)
                                || (is_unicode_combining_mark(ch)
                                    && reg.face(last.3).is_some_and(|f| f.glyph_id(ch) != 0)))
                        {
                            last.3
                        } else {
                            reg.resolve_char_fallback(primary_face_id, ch)
                                .map(|(fid, _)| fid)
                                .unwrap_or(primary_face_id)
                        }
                    } else if (is_shaping_joiner_control(ch) || is_variation_selector(ch))
                        && idx + 1 < vrun.logical_end
                        && scripts[idx + 1] == sc
                    {
                        reg.resolve_char_fallback(primary_face_id, chars[idx + 1])
                            .map(|(fid, _)| fid)
                            .unwrap_or(primary_face_id)
                    } else {
                        reg.resolve_char_fallback(primary_face_id, ch)
                            .map(|(fid, _)| fid)
                            .unwrap_or(primary_face_id)
                    }
                } else {
                    primary_face_id
                };
                if let Some(last) = sub_runs.last_mut() {
                    if last.2 == sc && last.3 == resolved_face_id {
                        last.1 = idx + 1;
                        continue;
                    }
                }
                sub_runs.push((idx, idx + 1, sc, resolved_face_id));
            }

            if is_rtl {
                sub_runs.reverse();
            }

            for (s_start, s_end, script, face_id) in sub_runs {
                let active_face = registry_opt
                    .and_then(|r| r.face(face_id))
                    .unwrap_or(primary_face);
                let run_glyphs = Self::shape_homogeneous_run_cached(
                    &chars[s_start..s_end],
                    &char_u16_spans[s_start..s_end],
                    active_face,
                    face_id,
                    script,
                    vrun.level,
                    font_size,
                    features,
                    cache,
                    &mut pruned_checks,
                );
                out_glyphs.extend(run_glyphs);
            }
        }

        let total_adv: i32 = out_glyphs.iter().map(|g| g.x_advance.0).sum();
        ShapedLine {
            glyphs: out_glyphs,
            total_advance: Q26Pt(total_adv),
            base_bidi_level: bidi.base_level,
            word_cache_hits: cache.hits.saturating_sub(hits_before),
            word_cache_misses: cache.misses.saturating_sub(misses_before),
            pruned_table_checks: pruned_checks,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn shape_homogeneous_run_cached(
        run_chars: &[char],
        run_u16_spans: &[(u32, u16)],
        face: &FontFace,
        face_id: usize,
        script: Script,
        bidi_level: u8,
        font_size: Q26Pt,
        features: &OpenTypeFeatureSet,
        cache: &mut ShapingWordCache,
        pruned_checks: &mut usize,
    ) -> Vec<ShapedGlyph> {
        if run_chars.is_empty() {
            return Vec::new();
        }
        let is_rtl = (bidi_level & 1) == 1;
        if !is_rtl && run_chars.len() > 2 && run_chars.contains(&' ') {
            let kern_enabled = features.has_bit(OpenTypeFeatureSet::BIT_KERN);
            let mut combined: Vec<ShapedGlyph> = Vec::with_capacity(run_chars.len());
            let mut seg_start = 0usize;
            while seg_start < run_chars.len() {
                let is_sp = run_chars[seg_start] == ' ';
                let mut seg_end = seg_start + 1;
                while seg_end < run_chars.len() && (run_chars[seg_end] == ' ') == is_sp {
                    seg_end += 1;
                }
                let piece = Self::shape_atomic_segment(
                    &run_chars[seg_start..seg_end],
                    &run_u16_spans[seg_start..seg_end],
                    face,
                    face_id,
                    script,
                    bidi_level,
                    font_size,
                    features,
                    cache,
                    pruned_checks,
                );
                if kern_enabled && !combined.is_empty() && !piece.is_empty() {
                    if let (Some(prev_idx), Some(next_glyph)) = (
                        combined.iter().rposition(|g| !g.is_mark),
                        piece.iter().find(|g| !g.is_mark),
                    ) {
                        let kern_units = face
                            .pair_kerning_units(combined[prev_idx].glyph_id, next_glyph.glyph_id);
                        if kern_units != 0 {
                            let delta_q26 =
                                face.design_units_to_q26(kern_units as i32, font_size).0;
                            combined[prev_idx].x_advance =
                                Q26Pt((combined[prev_idx].x_advance.0 + delta_q26).max(0));
                        }
                    }
                }
                combined.extend(piece);
                seg_start = seg_end;
            }
            return combined;
        }

        Self::shape_atomic_segment(
            run_chars,
            run_u16_spans,
            face,
            face_id,
            script,
            bidi_level,
            font_size,
            features,
            cache,
            pruned_checks,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn shape_atomic_segment(
        seg_chars: &[char],
        seg_u16_spans: &[(u32, u16)],
        face: &FontFace,
        face_id: usize,
        script: Script,
        bidi_level: u8,
        font_size: Q26Pt,
        features: &OpenTypeFeatureSet,
        cache: &mut ShapingWordCache,
        pruned_checks: &mut usize,
    ) -> Vec<ShapedGlyph> {
        let base_u16 = seg_u16_spans[0].0;
        let use_cache = seg_chars.len() <= 48 && features.extra_tags.is_empty();
        let cache_key = if use_cache {
            compute_word_cache_key(
                face.fingerprint,
                face_id,
                font_size,
                features.mask_u64,
                bidi_level,
                script,
                seg_chars,
                seg_u16_spans,
            )
        } else {
            0
        };

        if use_cache {
            if let Some(hit) = cache.lookup(cache_key, base_u16) {
                return hit;
            }
        }

        let is_rtl = (bidi_level & 1) == 1;
        let arabic_forms = if script == Script::Arabic {
            compute_arabic_joining_forms(seg_chars)
        } else {
            Vec::new()
        };

        let mut slots: Vec<ShapingSlot> = Vec::with_capacity(seg_chars.len());
        let mut slot_chars: Vec<char> = Vec::with_capacity(seg_chars.len());
        let mut joiner_clusters: Vec<(u32, u16)> = Vec::new();
        let mut mark_clusters: Vec<u32> = Vec::new();
        let mut idx = 0usize;
        while idx < seg_chars.len() {
            let mut ch = seg_chars[idx];
            if is_rtl {
                if let Some(mir) = bidi_mirror_char(ch) {
                    ch = mir;
                }
            }
            let (u16_pos, mut u16_len) = seg_u16_spans[idx];
            let mut vs_opt: Option<char> = None;
            if idx + 1 < seg_chars.len() && is_variation_selector(seg_chars[idx + 1]) {
                vs_opt = Some(seg_chars[idx + 1]);
                u16_len = u16_len.saturating_add(seg_u16_spans[idx + 1].1);
            }

            if !is_default_ignorable_control(ch) {
                let gid = face.cmap.resolve_with_optional_vs(ch, vs_opt);
                let form = arabic_forms
                    .get(idx)
                    .copied()
                    .unwrap_or(ArabicPositionalForm::None);
                if is_shaping_joiner_control(ch) {
                    joiner_clusters.push((u16_pos, u16_len));
                } else if is_unicode_combining_mark(ch) {
                    mark_clusters.push(u16_pos);
                }
                slots.push(ShapingSlot::new(gid, u16_pos, u16_len, form));
                slot_chars.push(ch);
            }
            idx += if vs_opt.is_some() { 2 } else { 1 };
        }

        let mask: FontTableBitmask64 = face.table_mask();
        let script_tag = script.to_opentype_tag();
        let gdef_clone = if mask.has(SfntTag::GDEF) {
            cache.gdef_for_face(face).cloned()
        } else {
            *pruned_checks += 1;
            None
        };

        let morx_enabled = features.has_bit(OpenTypeFeatureSet::BIT_LIGA)
            || features.has_bit(OpenTypeFeatureSet::BIT_CLIG)
            || features.has_bit(OpenTypeFeatureSet::BIT_RLIG)
            || features.has_bit(OpenTypeFeatureSet::BIT_CALT)
            || features.has_bit(OpenTypeFeatureSet::BIT_CCMP)
            || (script.is_complex_joining()
                && (features.has_bit(OpenTypeFeatureSet::BIT_ISOL)
                    || features.has_bit(OpenTypeFeatureSet::BIT_INIT)
                    || features.has_bit(OpenTypeFeatureSet::BIT_MEDI)
                    || features.has_bit(OpenTypeFeatureSet::BIT_FINA)));

        let pre_gsub_len = slots.len();
        let mut gsub_active_lookups = 0usize;
        let mut morx_ran = false;
        if mask.has(SfntTag::GSUB) {
            if let Some(gsub_raw) = face.raw_table(SfntTag::GSUB) {
                let gsub_feats = features.gsub_tags_for_script(script);
                gsub_active_lookups = apply_gsub_table_returning_active_count(
                    gsub_raw,
                    gdef_clone.as_ref(),
                    script_tag,
                    None,
                    &gsub_feats,
                    &mut slots,
                );
            }
        } else if mask.has(SfntTag::MORX) && morx_enabled {
            *pruned_checks += 1;
            if let Some(morx) = &face.morx {
                let mut aat_buf: Vec<(u16, u32, u16)> = slots
                    .iter()
                    .map(|s| (s.gid, s.cluster_utf16, s.cluster_utf16_len))
                    .collect();
                if is_rtl {
                    aat_buf.reverse();
                }
                morx.apply_default_substitutions(&mut aat_buf);
                if is_rtl {
                    aat_buf.reverse();
                }
                slots = aat_buf
                    .into_iter()
                    .map(|(g, c, l)| ShapingSlot::new(g, c, l, ArabicPositionalForm::None))
                    .collect();
                morx_ran = true;
            }
        } else {
            *pruned_checks += 1;
        }

        if script == Script::Arabic && gsub_active_lookups == 0 && !morx_ran {
            apply_arabic_presentation_forms_fallback(face, &mut slots, &slot_chars, features);
        }

        let mut base_adv_units: Vec<i32> = Vec::with_capacity(slots.len());
        let mut is_mark_flags: Vec<bool> = Vec::with_capacity(slots.len());
        let mut is_joiner_flags: Vec<bool> = Vec::with_capacity(slots.len());
        for s in &slots {
            let gdef_cls = gdef_clone.as_ref().map(|gd| gd.glyph_class(s.gid));
            let is_mark = match gdef_cls {
                Some(GlyphClass::Mark) => true,
                Some(GlyphClass::Base | GlyphClass::Ligature | GlyphClass::Component) => false,
                None | Some(GlyphClass::Unclassified) => {
                    mark_clusters.binary_search(&s.cluster_utf16).is_ok()
                }
            };
            let is_joiner = is_unconsumed_joiner_slot(s, &joiner_clusters);
            is_mark_flags.push(is_mark);
            is_joiner_flags.push(is_joiner);
            base_adv_units.push(if is_mark || is_joiner {
                0
            } else {
                face.glyph_advance_units(s.gid)
            });
        }

        let mut pos_adjusts = vec![GlyphPosAdjust::default(); slots.len()];
        let mut gpos_outcome = GposApplyOutcome::default();
        if mask.has(SfntTag::GPOS) {
            if let Some(gpos_raw) = face.raw_table(SfntTag::GPOS) {
                let gpos_feats = features.gpos_tags();
                let budget = SecurityBudget::strict_default();
                gpos_outcome = apply_gpos_table_detailed(
                    gpos_raw,
                    gdef_clone.as_ref(),
                    script_tag,
                    None,
                    &gpos_feats,
                    &slots,
                    &base_adv_units,
                    &mut pos_adjusts,
                    &budget,
                );
            }
        } else {
            *pruned_checks += 1;
        }

        if !gpos_outcome.kern_applied
            && (mask.has(SfntTag::KERN) || mask.has(SfntTag::KERX))
            && features.has_bit(OpenTypeFeatureSet::BIT_KERN)
        {
            let mut vis_indices: Vec<usize> = (0..slots.len())
                .filter(|&i| !is_mark_flags[i] && !is_joiner_flags[i])
                .collect();
            if is_rtl {
                vis_indices.reverse();
            }
            if vis_indices.len() >= 2 {
                let vis_gids: Vec<u16> = vis_indices.iter().map(|&i| slots[i].gid).collect();
                let mut vis_adj = vec![0i32; vis_gids.len()];
                if face.apply_aat_kerning_slice(&vis_gids, &mut vis_adj) {
                    for (k, &orig_idx) in vis_indices.iter().enumerate() {
                        let v = vis_adj[k];
                        if v != 0 {
                            pos_adjusts[orig_idx].x_advance += v;
                            if is_rtl {
                                pos_adjusts[orig_idx].x_placement += v;
                            }
                        }
                    }
                }
            }
        }

        let mut yakumono_q26 = if !gpos_outcome.halt_applied
            && features.has_bit(OpenTypeFeatureSet::BIT_HALT)
            && slots.len() == pre_gsub_len
            && slots.len() > 1
        {
            compute_cjk_optical_spacings_q26(
                &slot_chars,
                font_size,
                CjkOpticalSpacingConfig::default(),
            )
        } else {
            Vec::new()
        };

        if is_joiner_flags.iter().any(|&flag| flag) {
            let mut kept_slots = Vec::with_capacity(slots.len());
            let mut kept_adv = Vec::with_capacity(slots.len());
            let mut kept_pos = Vec::with_capacity(slots.len());
            let mut kept_marks = Vec::with_capacity(slots.len());
            let mut kept_yk = if yakumono_q26.is_empty() {
                Vec::new()
            } else {
                Vec::with_capacity(yakumono_q26.len())
            };
            for i in 0..slots.len() {
                if is_joiner_flags[i] {
                    continue;
                }
                kept_slots.push(slots[i]);
                kept_adv.push(base_adv_units[i]);
                kept_pos.push(pos_adjusts[i]);
                kept_marks.push(is_mark_flags[i]);
                if let Some(&yk) = yakumono_q26.get(i) {
                    kept_yk.push(yk);
                }
            }
            slots = kept_slots;
            base_adv_units = kept_adv;
            pos_adjusts = kept_pos;
            is_mark_flags = kept_marks;
            yakumono_q26 = kept_yk;
        }

        if is_rtl && slots.len() > 1 {
            let mut order: Vec<usize> = Vec::with_capacity(slots.len());
            let mut i = slots.len();
            while i > 0 {
                let end_m = i;
                i -= 1;
                while i > 0 && is_mark_flags[end_m - 1] && is_mark_flags[i] {
                    i -= 1;
                }
                if is_mark_flags[end_m - 1] && !is_mark_flags[i] {
                    for k in i..end_m {
                        order.push(k);
                    }
                } else {
                    order.push(end_m - 1);
                    i = end_m - 1;
                }
            }
            slots = order.iter().map(|&k| slots[k]).collect();
            base_adv_units = order.iter().map(|&k| base_adv_units[k]).collect();
            pos_adjusts = order.iter().map(|&k| pos_adjusts[k]).collect();
            is_mark_flags = order.iter().map(|&k| is_mark_flags[k]).collect();
        }

        let mut shaped = Vec::with_capacity(slots.len());
        for i in 0..slots.len() {
            let s = slots[i];
            let adj = pos_adjusts[i];
            let is_lig = !is_mark_flags[i]
                && (s.lig_id != 0
                    || gdef_clone
                        .as_ref()
                        .map(|gd| gd.glyph_class(s.gid) == GlyphClass::Ligature)
                        .unwrap_or(false));
            let adv_u = (base_adv_units[i] + adj.x_advance).max(0);
            let (yk_dx, yk_dadv) = yakumono_q26.get(i).copied().unwrap_or((0, 0));
            let base_adv_q26 = if is_mark_flags[i] && adj.x_advance == 0 {
                0
            } else {
                face.design_units_to_q26(adv_u, font_size).0
            };
            shaped.push(ShapedGlyph {
                face_id,
                glyph_id: s.gid,
                cluster_utf16: s.cluster_utf16,
                cluster_utf16_len: s.cluster_utf16_len,
                x_advance: Q26Pt((base_adv_q26 + yk_dadv).max(0)),
                y_advance: face.design_units_to_q26(adj.y_advance, font_size),
                x_offset: Q26Pt(face.design_units_to_q26(adj.x_placement, font_size).0 + yk_dx),
                y_offset: face.design_units_to_q26(adj.y_placement, font_size),
                bidi_level,
                is_ligature: is_lig,
                is_mark: is_mark_flags[i],
            });
        }

        if use_cache {
            cache.insert(cache_key, base_u16, &shaped);
        }
        shaped
    }
}

#[inline]
const fn is_variation_selector(ch: char) -> bool {
    let u = ch as u32;
    (u >= 0xFE00 && u <= 0xFE0F) || (u >= 0xE0100 && u <= 0xE01EF)
}

#[inline]
const fn is_shaping_joiner_control(ch: char) -> bool {
    matches!(ch, '\u{200C}' | '\u{200D}')
}

#[inline]
const fn is_default_ignorable_control(ch: char) -> bool {
    matches!(
        ch as u32,
        0x00AD | 0x200B | 0x200E..=0x200F | 0x202A..=0x202E | 0x2060..=0x2069 | 0xFEFF
    )
}

#[inline]
fn is_unconsumed_joiner_slot(slot: &ShapingSlot, joiner_clusters: &[(u32, u16)]) -> bool {
    if joiner_clusters.is_empty() || slot.lig_id != 0 {
        return false;
    }
    joiner_clusters.iter().any(|&(u16_pos, u16_len)| {
        slot.cluster_utf16 == u16_pos && slot.cluster_utf16_len == u16_len
    })
}

/// Applies Unicode Arabic Presentation Forms-B (`U+FE81..=U+FEFC`) contextual forms and
/// `lam`+`alef` ligatures only when a font provides no active `GSUB` `arab` or `morx` lookups.
fn apply_arabic_presentation_forms_fallback(
    face: &FontFace,
    slots: &mut Vec<ShapingSlot>,
    slot_chars: &[char],
    features: &OpenTypeFeatureSet,
) {
    if slots.len() != slot_chars.len() || slots.is_empty() {
        return;
    }
    let allow_lig = features.has_bit(OpenTypeFeatureSet::BIT_RLIG)
        || features.has_bit(OpenTypeFeatureSet::BIT_LIGA);
    let mut out_slots = Vec::with_capacity(slots.len());
    let mut next_lig_id: u8 = 1;
    let mut i = 0usize;

    while i < slots.len() {
        let ch = slot_chars[i];
        if allow_lig && ch == '\u{0644}' {
            let mut j = i + 1;
            while j < slots.len() && is_unicode_combining_mark(slot_chars[j]) {
                j += 1;
            }
            if j < slots.len() {
                if let Some(lig_ch) = arabic_lam_alef_ligature(slot_chars[j], slots[i].arabic_form)
                {
                    let lig_gid = face.glyph_id(lig_ch);
                    if lig_gid != 0 {
                        let lig_id = next_lig_id;
                        next_lig_id = next_lig_id.wrapping_add(1).max(1);
                        let min_u16 = slots[i].cluster_utf16;
                        let end_u16 = slots[j]
                            .cluster_utf16
                            .saturating_add(slots[j].cluster_utf16_len as u32);
                        let span_u16 = end_u16.saturating_sub(min_u16).min(u16::MAX as u32) as u16;
                        out_slots.push(ShapingSlot {
                            gid: lig_gid,
                            cluster_utf16: min_u16,
                            cluster_utf16_len: span_u16,
                            arabic_form: slots[i].arabic_form,
                            lig_id,
                            lig_comp: 0,
                        });
                        for mark in &slots[(i + 1)..j] {
                            let mut m = *mark;
                            m.cluster_utf16 = min_u16;
                            m.cluster_utf16_len = span_u16;
                            m.lig_id = lig_id;
                            m.lig_comp = 0;
                            out_slots.push(m);
                        }
                        i = j + 1;
                        continue;
                    }
                }
            }
        }

        let mut slot = slots[i];
        let form_enabled = match slot.arabic_form {
            ArabicPositionalForm::Isolated => features.has_bit(OpenTypeFeatureSet::BIT_ISOL),
            ArabicPositionalForm::Initial => features.has_bit(OpenTypeFeatureSet::BIT_INIT),
            ArabicPositionalForm::Medial => features.has_bit(OpenTypeFeatureSet::BIT_MEDI),
            ArabicPositionalForm::Final => features.has_bit(OpenTypeFeatureSet::BIT_FINA),
            ArabicPositionalForm::None => false,
        };
        if form_enabled {
            if let Some(pf_ch) = arabic_presentation_form(ch, slot.arabic_form) {
                let pf_gid = face.glyph_id(pf_ch);
                if pf_gid != 0 {
                    slot.gid = pf_gid;
                }
            }
        }
        out_slots.push(slot);
        i += 1;
    }

    *slots = out_slots;
}

#[allow(clippy::too_many_arguments)]
fn compute_word_cache_key(
    font_fp: u64,
    face_id: usize,
    font_size: Q26Pt,
    feature_mask: u64,
    bidi_level: u8,
    script: Script,
    chars: &[char],
    u16_spans: &[(u32, u16)],
) -> u64 {
    let mut buf = [0u8; 32];
    buf[0..8].copy_from_slice(&font_fp.to_le_bytes());
    buf[8..12].copy_from_slice(&(face_id as u32).to_le_bytes());
    buf[12..16].copy_from_slice(&font_size.0.to_le_bytes());
    buf[16..24].copy_from_slice(&feature_mask.to_le_bytes());
    buf[24] = bidi_level;
    buf[25] = script as u8;
    let mut h = fnv1a64_fingerprint(&buf[0..26]);
    for (idx, &c) in chars.iter().enumerate() {
        for b in (c as u32).to_le_bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x0100_0000_01B3);
        }
        let ulen = u16_spans.get(idx).map(|s| s.1).unwrap_or(1);
        for b in ulen.to_le_bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x0100_0000_01B3);
        }
    }
    h
}
