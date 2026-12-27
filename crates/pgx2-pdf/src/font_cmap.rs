#![forbid(unsafe_code)]

//! Per-family TrueType CIDFontType2 subsetting, `/ToUnicode` CMap generation,
//! Base14 fallback metrics, and GPOS/kern `TJ` glyph-run encoding.

use crate::objects::{PdfDocumentBuilder, PdfError, PdfObjId, PdfValue};
use pgx2_contracts::SecurityBudget;
use pgx2_font::{
    assemble_sfnt_binary, DesignGlyphOutline, DesignOutlineCmd, DesignPoint, FontFace,
    FontRegistry, SfntTag,
};
use pgx2_layout::{PageScene, PositionedLine};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Arc;

/// Standard PDF Base14 Helvetica fallback slots used only when no TrueType face is loaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Base14FontSlot {
    HelveticaRegular,
    HelveticaBold,
    HelveticaOblique,
    HelveticaBoldOblique,
}

impl Base14FontSlot {
    #[inline]
    pub const fn resource_name(self) -> &'static str {
        match self {
            Self::HelveticaRegular => "F1",
            Self::HelveticaBold => "F2",
            Self::HelveticaOblique => "F3",
            Self::HelveticaBoldOblique => "F4",
        }
    }

    #[inline]
    pub const fn postscript_name(self) -> &'static str {
        match self {
            Self::HelveticaRegular => "Helvetica",
            Self::HelveticaBold => "Helvetica-Bold",
            Self::HelveticaOblique => "Helvetica-Oblique",
            Self::HelveticaBoldOblique => "Helvetica-BoldOblique",
        }
    }

    #[inline]
    pub const fn select(bold: bool, italic: bool) -> Self {
        match (bold, italic) {
            (false, false) => Self::HelveticaRegular,
            (true, false) => Self::HelveticaBold,
            (false, true) => Self::HelveticaOblique,
            (true, true) => Self::HelveticaBoldOblique,
        }
    }
}

/// Legacy single-run encoded span returned by [`PdfFontTable::segment_and_encode_text`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PdfEncodedSpan {
    Ascii {
        slot: Base14FontSlot,
        literal: String,
        advance_1000: u32,
    },
    UnicodeCid {
        resource_name: &'static str,
        hex_cids: String,
        advance_1000: u32,
    },
}

/// Element inside a PDF `TJ` operator array for CIDFontType2 text emission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PdfTjItem {
    Cid(u16),
    Adjust(i32),
}

/// Styled span emitted into a PDF content stream with per-family CID or Base14 fallback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StyledPdfSpan {
    Ascii {
        slot: Base14FontSlot,
        literal: String,
        advance_1000: u32,
    },
    CidTj {
        resource_name: String,
        items: Vec<PdfTjItem>,
        synthetic_bold: bool,
        synthetic_italic: bool,
        advance_1000: i32,
    },
}

/// Resource name of the legacy embedded regular CID font subset.
pub const CID_REGULAR_RESOURCE: &str = "F5";
/// Resource name of the legacy embedded bold CID font subset.
pub const CID_BOLD_RESOURCE: &str = "F6";

const FONT_FILE2_REGULAR_SALT: u64 = 0x5454_4632;
const FONT_FILE2_BOLD_SALT: u64 = 0x5454_4642;
const FONT_FILE2_SLOT_BASE_SALT: u64 = 0x5454_4650_0000_0000;
const SUBSET_FAMILY_REGULAR: &str = "PGX2SubsetGothic";
const SUBSET_FAMILY_BOLD: &str = "PGX2SubsetGothicBold";

/// Stroke width, relative to the font size, used to embolden glyphs when no bold face exists.
pub const SYNTHETIC_BOLD_STROKE_EM: f32 = 0.03;

/// Global CID lookup key unifying single scalar values and shaped ligatures.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum CidKey {
    Char(char),
    Ligature { unicode: String, glyph_id: u16 },
}

/// Deterministic key identifying one embedded TrueType CIDFontType2 subset slot.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct EmbeddedFontKey {
    face_key: String,
    bold: bool,
    italic: bool,
}

/// Per-glyph record stored inside an embedded font slot.
#[derive(Debug, Clone)]
struct SlotGlyphEntry {
    unicode: String,
    source_char: Option<char>,
    gid_override: Option<u16>,
    width_1000: u16,
    fallback_face_id: Option<usize>,
}

/// Embedded TrueType CIDFontType2 subset slot for a `(family, bold, italic)` variant.
#[derive(Debug, Clone)]
struct EmbeddedFontSlot {
    resource_name: String,
    ps_base_name: String,
    face: FontFace,
    bold: bool,
    italic: bool,
    synthetic_bold: bool,
    synthetic_italic: bool,
    used_glyphs: BTreeMap<u16, SlotGlyphEntry>,
}

/// Document-wide PDF font registry managing per-family TrueType CID subsets and Base14 fallback.
#[derive(Debug, Clone, Default)]
pub struct PdfFontTable {
    char_to_cid: BTreeMap<char, u16>,
    cid_to_char: Vec<(u16, char)>,
    cid_widths_1000: Vec<(u16, u16)>,
    cid_bold_widths_1000: Vec<u16>,
    injected_face: Option<FontFace>,
    bold_face: Option<FontFace>,
    italic_face: Option<FontFace>,
    bold_italic_face: Option<FontFace>,
    host_injected: bool,
    registry: Option<FontRegistry>,
    global_cid_map: BTreeMap<CidKey, u16>,
    next_global_cid: u16,
    slot_lookup: BTreeMap<EmbeddedFontKey, usize>,
    embedded_slots: Vec<EmbeddedFontSlot>,
}

/// Parses `raw` and picks the face whose name best matches `query`.
fn face_from_bytes(raw: Arc<Vec<u8>>, query: &str, budget: &SecurityBudget) -> Option<FontFace> {
    FontFace::from_arc_matching(Arc::clone(&raw), query, budget)
        .or_else(|_| FontFace::from_arc_matching(raw, "", budget))
        .ok()
}

/// Resolves the bold face without mixing families.
///
/// An explicit bold font wins. When the host injected only a regular font, the bold member of
/// the same collection is used if one exists; otherwise bold is synthesized from the regular
/// outlines instead of borrowing an unrelated system family. Without any injected font the
/// system bold face is used.
fn resolve_bold_face(
    regular: Option<&Arc<Vec<u8>>>,
    bold: Option<&[u8]>,
    has_injected_regular: bool,
    budget: &SecurityBudget,
) -> Option<FontFace> {
    if let Some(face) = bold.and_then(|raw| face_from_bytes(Arc::new(raw.to_vec()), "Bold", budget))
    {
        return Some(face);
    }
    if has_injected_regular {
        return regular
            .and_then(|arc| FontFace::from_arc_matching(Arc::clone(arc), "Bold", budget).ok())
            .filter(FontFace::is_bold);
    }
    FontRegistry::discover_default_unicode_bold_face(budget)
}

/// Computes the 1000-em advance width of a character in `face` if present in its cmap.
fn face_width_1000(face: &FontFace, ch: char) -> Option<u16> {
    let real_gid = face.glyph_id(ch);
    if real_gid == 0 {
        return None;
    }
    Some(face_gid_width_1000(face, real_gid))
}

/// Computes the 1000-em advance width of a glyph ID in `face`.
fn face_gid_width_1000(face: &FontFace, real_gid: u16) -> u16 {
    let upem = (face.units_per_em().max(1)) as i64;
    let adv = face.glyph_advance_units(real_gid) as i64;
    if adv <= 0 {
        return 0;
    }
    ((adv * 1000 + upem / 2) / upem).clamp(50, 2000) as u16
}

/// Produces a sanitized ASCII PostScript-safe font identifier from a raw family/PostScript name.
fn sanitize_ps_font_name(raw: &str, fallback: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(48));
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch);
            if out.len() >= 44 {
                break;
            }
        }
    }
    if out.is_empty() {
        fallback.to_string()
    } else {
        out
    }
}

/// Deterministic 6-uppercase-letter PDF subset prefix tag (ISO 32000-1 §9.6.4) for slot index.
fn subset_tag_for_index(slot_idx: usize) -> String {
    let a = b'A' + ((slot_idx / (26 * 26)) % 26) as u8;
    let b = b'A' + ((slot_idx / 26) % 26) as u8;
    let c = b'A' + (slot_idx % 26) as u8;
    format!("PGX{}{}{}", a as char, b as char, c as char)
}

/// Computes a canonical lookup tag for an already-resolved `FontFace`.
fn canonical_face_tag(face: &FontFace) -> String {
    let ps = face.names.postscript_name.trim();
    let base = if !ps.is_empty() {
        ps
    } else {
        face.names.effective_family()
    };
    let clean: String = base
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if clean.is_empty() {
        "defaultface".to_string()
    } else {
        clean
    }
}

/// Slices a UTF-16 cluster range from `line_text`, returning an empty string if out of range.
fn slice_utf16_cluster(line_text: &str, rel_u16_start: u32, rel_u16_len: u16) -> String {
    if rel_u16_len == 0 {
        return String::new();
    }
    let start = rel_u16_start as usize;
    let end = start.saturating_add(rel_u16_len as usize);
    let mut cur_u16 = 0usize;
    let mut out = String::new();
    for ch in line_text.chars() {
        let len_u16 = ch.len_utf16();
        let next_u16 = cur_u16 + len_u16;
        if next_u16 > start && cur_u16 < end {
            out.push(ch);
        }
        cur_u16 = next_u16;
        if cur_u16 >= end {
            break;
        }
    }
    out
}

impl PdfFontTable {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_font_bytes(font_bytes: &[u8], budget: &SecurityBudget) -> Self {
        Self::with_system_or_injected_fonts(Some(font_bytes), None, budget)
    }

    pub fn with_system_or_injected_font(
        injected_ttf: Option<&[u8]>,
        budget: &SecurityBudget,
    ) -> Self {
        Self::with_system_or_injected_fonts(injected_ttf, None, budget)
    }

    /// Builds a font table from optional host-supplied regular and bold font bytes.
    ///
    /// Missing faces fall back to the system defaults; see [`Self::bold_is_synthetic`] for how
    /// the bold subset is produced when no bold outlines can be resolved.
    pub fn with_system_or_injected_fonts(
        regular_ttf: Option<&[u8]>,
        bold_ttf: Option<&[u8]>,
        budget: &SecurityBudget,
    ) -> Self {
        Self::for_scene(None, None, None, regular_ttf, bold_ttf, budget)
    }

    /// Builds a font table aware of the scene's `FontRegistry`, shaping faces, and optional host fonts.
    pub(crate) fn for_scene(
        scene_registry: Option<&FontRegistry>,
        scene_regular: Option<&FontFace>,
        scene_bold: Option<&FontFace>,
        regular_ttf: Option<&[u8]>,
        bold_ttf: Option<&[u8]>,
        budget: &SecurityBudget,
    ) -> Self {
        if budget.validate().is_err() {
            return Self::new();
        }
        let regular_arc = regular_ttf.map(|raw| Arc::new(raw.to_vec()));
        let injected_regular = regular_arc
            .as_ref()
            .and_then(|arc| face_from_bytes(Arc::clone(arc), "Regular", budget));
        let host_injected = injected_regular.is_some() || bold_ttf.is_some();
        let bold_face = resolve_bold_face(
            regular_arc.as_ref(),
            bold_ttf,
            injected_regular.is_some(),
            budget,
        );
        let italic_face = if injected_regular.is_some() {
            regular_arc
                .as_ref()
                .and_then(|arc| FontFace::from_arc_matching(Arc::clone(arc), "Italic", budget).ok())
                .filter(|f| f.is_italic() && !f.is_bold())
        } else {
            None
        };
        let bold_italic_face = if injected_regular.is_some() {
            regular_arc
                .as_ref()
                .and_then(|arc| {
                    FontFace::from_arc_matching(Arc::clone(arc), "BoldItalic", budget).ok()
                })
                .filter(|f| f.is_bold() && f.is_italic())
        } else {
            None
        };

        let registry = if host_injected {
            None
        } else if let Some(reg) = scene_registry {
            if reg.face_count() > 0 {
                Some(reg.clone())
            } else {
                let sys = FontRegistry::shared_system_defaults();
                (sys.face_count() > 0).then(|| (*sys).clone())
            }
        } else {
            let sys = FontRegistry::shared_system_defaults();
            (sys.face_count() > 0).then(|| (*sys).clone())
        };

        let face = injected_regular
            .or_else(|| scene_regular.cloned())
            .or_else(|| FontRegistry::discover_default_unicode_face(budget));
        let final_bold = if host_injected {
            bold_face
        } else {
            bold_face.or_else(|| scene_bold.cloned())
        };

        Self {
            injected_face: face,
            bold_face: final_bold,
            italic_face,
            bold_italic_face,
            host_injected,
            registry,
            ..Self::default()
        }
    }

    /// Returns `true` when at least one TrueType font face or registry is available for embedding.
    #[inline]
    pub(crate) fn has_truetype_source(&self) -> bool {
        self.injected_face.is_some()
            || self.bold_face.is_some()
            || self.registry.as_ref().is_some_and(|r| r.face_count() > 0)
    }

    #[inline]
    pub fn unique_unicode_cid_count(&self) -> usize {
        if !self.global_cid_map.is_empty() {
            self.global_cid_map.len()
        } else {
            self.cid_to_char.len()
        }
    }

    /// Reports whether bold CID text is emboldened by stroking regular outlines.
    #[inline]
    pub fn bold_is_synthetic(&self) -> bool {
        self.bold_face.is_none()
    }

    fn resolve_char_width_1000(&self, ch: char) -> u16 {
        self.injected_face
            .as_ref()
            .and_then(|face| face_width_1000(face, ch))
            .unwrap_or_else(|| unicode_char_width_1000(ch))
    }

    fn resolve_bold_char_width_1000(&self, ch: char, regular_width: u16) -> u16 {
        self.bold_face
            .as_ref()
            .and_then(|face| face_width_1000(face, ch))
            .unwrap_or(regular_width)
    }

    pub fn intern_unicode_char(&mut self, ch: char) -> u16 {
        if let Some(&cid) = self.char_to_cid.get(&ch) {
            return cid;
        }
        let next_cid = ((self.cid_to_char.len() + 1).min(65534)) as u16;
        let w = self.resolve_char_width_1000(ch);
        let bold_w = self.resolve_bold_char_width_1000(ch, w);
        self.char_to_cid.insert(ch, next_cid);
        self.cid_to_char.push((next_cid, ch));
        self.cid_widths_1000.push((next_cid, w));
        self.cid_bold_widths_1000.push(bold_w);
        next_cid
    }

    fn alloc_global_cid(&mut self, key: CidKey) -> u16 {
        if let Some(&cid) = self.global_cid_map.get(&key) {
            return cid;
        }
        let next = self.next_global_cid.saturating_add(1).min(65534);
        self.next_global_cid = next;
        self.global_cid_map.insert(key, next);
        next
    }

    /// Resolves `(face, synthetic_bold, synthetic_italic)` for a requested `(family, bold, italic, monospace)`.
    fn resolve_style_face(
        &self,
        family: &str,
        bold: bool,
        italic: bool,
        monospace: bool,
    ) -> Option<(FontFace, bool, bool)> {
        if self.host_injected {
            let face_ref = match (bold, italic) {
                (true, true) => self
                    .bold_italic_face
                    .as_ref()
                    .or(self.bold_face.as_ref())
                    .or(self.italic_face.as_ref())
                    .or(self.injected_face.as_ref())?,
                (true, false) => self.bold_face.as_ref().or(self.injected_face.as_ref())?,
                (false, true) => self.italic_face.as_ref().or(self.injected_face.as_ref())?,
                (false, false) => self.injected_face.as_ref().or(self.bold_face.as_ref())?,
            };
            return Some((
                face_ref.clone(),
                bold && !face_ref.is_bold(),
                italic && !face_ref.is_italic(),
            ));
        }

        if let Some(ref reg) = self.registry {
            if let Some((_, face)) = reg.resolve_font_style(family, bold, italic, monospace) {
                let syn_b = bold && !face.is_bold();
                let syn_i = italic && !face.is_italic();
                return Some((face.clone(), syn_b, syn_i));
            }
        }

        if bold {
            if let Some(ref f) = self.bold_face {
                return Some((f.clone(), !f.is_bold(), italic && !f.is_italic()));
            }
        }
        self.injected_face
            .as_ref()
            .map(|f| (f.clone(), bold && !f.is_bold(), italic && !f.is_italic()))
    }

    /// Interns or fetches the embedded slot index for a resolved `FontFace` and style flags.
    fn ensure_slot_for_face(
        &mut self,
        face: FontFace,
        bold: bool,
        italic: bool,
        synthetic_bold: bool,
        synthetic_italic: bool,
    ) -> usize {
        let face_key = if self.host_injected {
            "injected".to_string()
        } else {
            canonical_face_tag(&face)
        };
        let key = EmbeddedFontKey {
            face_key,
            bold,
            italic,
        };
        if let Some(&idx) = self.slot_lookup.get(&key) {
            return idx;
        }
        let idx = self.embedded_slots.len();
        let resource_name = format!("F{}", idx + 5);
        let fallback_ps = if bold {
            SUBSET_FAMILY_BOLD
        } else {
            SUBSET_FAMILY_REGULAR
        };
        let raw_ps = if !face.names.postscript_name.trim().is_empty() {
            face.names.postscript_name.as_str()
        } else {
            face.names.effective_family()
        };
        let mut ps_base_name = sanitize_ps_font_name(raw_ps, fallback_ps);
        if synthetic_bold && !ps_base_name.contains("Bold") {
            ps_base_name.push_str("-Bold");
        }
        if synthetic_italic && !ps_base_name.contains("Italic") && !ps_base_name.contains("Oblique")
        {
            ps_base_name.push_str("-Italic");
        }
        self.embedded_slots.push(EmbeddedFontSlot {
            resource_name,
            ps_base_name,
            face,
            bold,
            italic,
            synthetic_bold,
            synthetic_italic,
            used_glyphs: BTreeMap::new(),
        });
        self.slot_lookup.insert(key, idx);
        idx
    }

    /// Interns a character into `slot_idx` and returns `(global_cid, width_1000, real_gid_in_slot_face)`.
    fn intern_char_in_slot(&mut self, slot_idx: usize, ch: char) -> (u16, u16, u16) {
        let cid = self.alloc_global_cid(CidKey::Char(ch));
        let face = &self.embedded_slots[slot_idx].face;
        let primary_gid = face.glyph_id(ch);

        if let Some(existing) = self.embedded_slots[slot_idx].used_glyphs.get(&cid) {
            return (cid, existing.width_1000, primary_gid);
        }

        let (width_1000, fallback_face_id) = if primary_gid != 0 {
            (face_gid_width_1000(face, primary_gid), None)
        } else if let Some(ref reg) = self.registry {
            if let Some((fb_id, fb_gid)) = reg.resolve_char_fallback(0, ch) {
                let w = reg
                    .face(fb_id)
                    .map(|fb| face_gid_width_1000(fb, fb_gid))
                    .unwrap_or_else(|| {
                        default_char_width_1000(ch, self.embedded_slots[slot_idx].bold)
                    });
                (w, Some(fb_id))
            } else {
                (
                    default_char_width_1000(ch, self.embedded_slots[slot_idx].bold),
                    None,
                )
            }
        } else {
            let sys = FontRegistry::shared_system_defaults();
            if let Some((fb_id, fb_gid)) = sys.resolve_char_fallback(0, ch) {
                let w = sys
                    .face(fb_id)
                    .map(|fb| face_gid_width_1000(fb, fb_gid))
                    .unwrap_or_else(|| {
                        default_char_width_1000(ch, self.embedded_slots[slot_idx].bold)
                    });
                (w, None)
            } else {
                (
                    default_char_width_1000(ch, self.embedded_slots[slot_idx].bold),
                    None,
                )
            }
        };

        self.embedded_slots[slot_idx].used_glyphs.insert(
            cid,
            SlotGlyphEntry {
                unicode: ch.to_string(),
                source_char: Some(ch),
                gid_override: (primary_gid != 0).then_some(primary_gid),
                width_1000,
                fallback_face_id,
            },
        );
        (cid, width_1000, primary_gid)
    }

    /// Interns a shaped glyph (single char or ligature) into `slot_idx` and returns `(global_cid, width_1000)`.
    fn intern_shaped_glyph_in_slot(
        &mut self,
        slot_idx: usize,
        glyph_id: u16,
        cluster_text: &str,
        is_ligature: bool,
    ) -> (u16, u16) {
        let mut chars = cluster_text.chars();
        let single_char = match (chars.next(), chars.next()) {
            (Some(c), None) if !is_ligature => Some(c),
            _ => None,
        };
        let key = match single_char {
            Some(c) => CidKey::Char(c),
            None => CidKey::Ligature {
                unicode: cluster_text.to_string(),
                glyph_id,
            },
        };
        let cid = self.alloc_global_cid(key);
        if let Some(existing) = self.embedded_slots[slot_idx].used_glyphs.get(&cid) {
            return (cid, existing.width_1000);
        }

        let face = &self.embedded_slots[slot_idx].face;
        let width_1000 = if glyph_id != 0 {
            face_gid_width_1000(face, glyph_id)
        } else if let Some(ch) = single_char {
            default_char_width_1000(ch, self.embedded_slots[slot_idx].bold)
        } else {
            500
        };
        self.embedded_slots[slot_idx].used_glyphs.insert(
            cid,
            SlotGlyphEntry {
                unicode: cluster_text.to_string(),
                source_char: single_char,
                gid_override: (glyph_id != 0).then_some(glyph_id),
                width_1000,
                fallback_face_id: None,
            },
        );
        (cid, width_1000)
    }

    /// Encodes a styled text run using per-family TrueType CIDFontType2 + GPOS/kern `TJ` adjustments,
    /// falling back to Base14 Helvetica only when no TrueType font is loaded.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn encode_styled_text_with_kerning(
        &mut self,
        text: &str,
        family: &str,
        font_size_pt: f32,
        bold: bool,
        italic: bool,
        monospace: bool,
        extra_word_space_pt: f32,
    ) -> Vec<StyledPdfSpan> {
        let Some((face, syn_b, syn_i)) = self.resolve_style_face(family, bold, italic, monospace)
        else {
            return self
                .segment_and_encode_text(text, bold, italic)
                .into_iter()
                .map(|sp| match sp {
                    PdfEncodedSpan::Ascii {
                        slot,
                        literal,
                        advance_1000,
                    } => StyledPdfSpan::Ascii {
                        slot,
                        literal,
                        advance_1000,
                    },
                    PdfEncodedSpan::UnicodeCid {
                        resource_name,
                        hex_cids,
                        advance_1000,
                    } => {
                        let mut items = Vec::new();
                        let mut i = 0usize;
                        while i + 4 <= hex_cids.len() {
                            if let Ok(c) = u16::from_str_radix(&hex_cids[i..i + 4], 16) {
                                items.push(PdfTjItem::Cid(c));
                            }
                            i += 4;
                        }
                        StyledPdfSpan::CidTj {
                            resource_name: resource_name.to_string(),
                            items,
                            synthetic_bold: bold && self.bold_is_synthetic(),
                            synthetic_italic: italic,
                            advance_1000: advance_1000 as i32,
                        }
                    }
                })
                .collect();
        };

        let slot_idx = self.ensure_slot_for_face(face, bold, italic, syn_b, syn_i);
        let upem = (self.embedded_slots[slot_idx].face.units_per_em().max(1)) as f32;
        let kern_scale = 1000.0 / upem;
        let extra_word_1000 = if extra_word_space_pt.abs() > 1.0e-3 && font_size_pt > 0.5 {
            ((extra_word_space_pt / font_size_pt) * 1000.0).round() as i32
        } else {
            0
        };

        let chars: Vec<char> = text
            .chars()
            .filter_map(|ch| {
                if ch == '\u{2007}' {
                    None
                } else if ch == '\u{00A0}' {
                    Some(' ')
                } else if (ch as u32) < 0x20 {
                    None
                } else {
                    Some(ch)
                }
            })
            .collect();
        if chars.is_empty() {
            return Vec::new();
        }

        let mut items: Vec<PdfTjItem> = Vec::with_capacity(chars.len() * 2);
        let mut total_adv_1000 = 0i32;

        let mut glyph_info: Vec<(u16, u16, u16, char)> = Vec::with_capacity(chars.len());
        for &ch in &chars {
            let (cid, w1000, gid) = self.intern_char_in_slot(slot_idx, ch);
            glyph_info.push((cid, w1000, gid, ch));
        }

        let face_ref = &self.embedded_slots[slot_idx].face;
        for i in 0..glyph_info.len() {
            let (cid, w1000, gid, ch) = glyph_info[i];
            items.push(PdfTjItem::Cid(cid));
            total_adv_1000 += w1000 as i32;

            let mut delta_adv_1000 = 0i32;
            if ch == ' ' && extra_word_1000 != 0 {
                delta_adv_1000 += extra_word_1000;
            }
            if i + 1 < glyph_info.len() {
                let next_gid = glyph_info[i + 1].2;
                if gid != 0 && next_gid != 0 {
                    let kern_units = face_ref.pair_kerning_units(gid, next_gid);
                    if kern_units != 0 {
                        let kern_1000 = ((kern_units as f32) * kern_scale).round() as i32;
                        delta_adv_1000 += kern_1000;
                    }
                }
            }
            if delta_adv_1000 != 0 {
                items.push(PdfTjItem::Adjust(-delta_adv_1000));
                total_adv_1000 += delta_adv_1000;
            }
        }

        let slot = &self.embedded_slots[slot_idx];
        vec![StyledPdfSpan::CidTj {
            resource_name: slot.resource_name.clone(),
            items,
            synthetic_bold: slot.synthetic_bold,
            synthetic_italic: slot.synthetic_italic,
            advance_1000: total_adv_1000,
        }]
    }

    /// Encodes a pre-shaped `PositionedLine` (`line.shaped`) directly into `TJ` spans with exact
    /// shaped glyph advances and kerning adjustments matching `pgx2-raster`.
    pub(crate) fn encode_shaped_line(
        &mut self,
        line: &PositionedLine,
        page: &PageScene,
        extra_word_space_pt: f32,
    ) -> Option<Vec<StyledPdfSpan>> {
        let shaped = line.shaped.as_ref()?;
        if shaped.glyphs.is_empty() || !self.has_truetype_source() {
            return None;
        }
        let fsz = line.font_size.to_f32().max(4.0);
        let extra_word_1000 = if extra_word_space_pt.abs() > 1.0e-3 {
            ((extra_word_space_pt / fsz) * 1000.0).round() as i32
        } else {
            0
        };

        let mut spans: Vec<StyledPdfSpan> = Vec::new();
        let mut cur_slot_idx: Option<usize> = None;
        let mut cur_items: Vec<PdfTjItem> = Vec::new();
        let mut cur_adv_1000 = 0i32;

        let flush = |slot_opt: &mut Option<usize>,
                     items: &mut Vec<PdfTjItem>,
                     adv: &mut i32,
                     slots: &[EmbeddedFontSlot],
                     out: &mut Vec<StyledPdfSpan>| {
            if let Some(si) = slot_opt.take() {
                if !items.is_empty() {
                    let s = &slots[si];
                    out.push(StyledPdfSpan::CidTj {
                        resource_name: s.resource_name.clone(),
                        items: std::mem::take(items),
                        synthetic_bold: s.synthetic_bold,
                        synthetic_italic: s.synthetic_italic,
                        advance_1000: *adv,
                    });
                }
                *adv = 0;
            }
        };

        for g in &shaped.glyphs {
            let rel_u16 = g.cluster_utf16.saturating_sub(line.utf16_start);
            let cluster_text = slice_utf16_cluster(&line.text, rel_u16, g.cluster_utf16_len.max(1));
            if cluster_text.is_empty() {
                continue;
            }

            let resolved_face = if self.host_injected {
                self.resolve_style_face(&line.font_family, line.bold, line.italic, false)
            } else {
                page.font_registry
                    .as_ref()
                    .and_then(|r| r.face(g.face_id))
                    .or_else(|| {
                        if line.bold {
                            page.bold_shaping_face
                                .as_ref()
                                .or(page.shaping_face.as_ref())
                        } else {
                            page.shaping_face.as_ref()
                        }
                    })
                    .map(|f| {
                        (
                            f.clone(),
                            line.bold && !f.is_bold(),
                            line.italic && !f.is_italic(),
                        )
                    })
                    .or_else(|| {
                        self.resolve_style_face(&line.font_family, line.bold, line.italic, false)
                    })
            };

            let (face, syn_b, syn_i) = resolved_face?;
            let slot_idx = self.ensure_slot_for_face(face, line.bold, line.italic, syn_b, syn_i);
            if cur_slot_idx != Some(slot_idx) {
                flush(
                    &mut cur_slot_idx,
                    &mut cur_items,
                    &mut cur_adv_1000,
                    &self.embedded_slots,
                    &mut spans,
                );
                cur_slot_idx = Some(slot_idx);
            }

            let effective_gid = if self.host_injected {
                let mut chs = cluster_text.chars();
                match (chs.next(), chs.next()) {
                    (Some(c), None) => self.embedded_slots[slot_idx].face.glyph_id(c),
                    _ => g.glyph_id,
                }
            } else {
                g.glyph_id
            };

            let (cid, w1000) = self.intern_shaped_glyph_in_slot(
                slot_idx,
                effective_gid,
                &cluster_text,
                g.is_ligature,
            );

            let mut shaped_adv_1000 = ((g.x_advance.to_pt_f32() / fsz) * 1000.0).round() as i32;
            if cluster_text == " " && extra_word_1000 != 0 {
                shaped_adv_1000 += extra_word_1000;
            }
            let x_off_1000 = ((g.x_offset.to_pt_f32() / fsz) * 1000.0).round() as i32;

            if x_off_1000 != 0 {
                cur_items.push(PdfTjItem::Adjust(-x_off_1000));
            }
            cur_items.push(PdfTjItem::Cid(cid));
            let post_adj = (w1000 as i32) - shaped_adv_1000 + x_off_1000;
            if post_adj != 0 {
                cur_items.push(PdfTjItem::Adjust(post_adj));
            }
            cur_adv_1000 += shaped_adv_1000;
        }

        flush(
            &mut cur_slot_idx,
            &mut cur_items,
            &mut cur_adv_1000,
            &self.embedded_slots,
            &mut spans,
        );
        Some(spans)
    }

    /// Measures a text run's exact advance width in points using resolved TrueType font metrics and
    /// GPOS/legacy pair kerning (falling back to Base14 estimates when no TrueType font is loaded).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn measure_text_width_pt(
        &self,
        text: &str,
        family: &str,
        font_size_pt: f32,
        bold: bool,
        italic: bool,
        monospace: bool,
        extra_word_space_pt: f32,
    ) -> f32 {
        if text.is_empty() || font_size_pt <= 0.0 {
            return 0.0;
        }
        let Some((face, _, _)) = self.resolve_style_face(family, bold, italic, monospace) else {
            let mut sum_1000 = 0u32;
            let mut spaces = 0usize;
            for ch in text.chars() {
                if ch == ' ' || ch == '\u{00A0}' {
                    spaces += 1;
                }
                if (0x20..=0x7E).contains(&(ch as u32)) {
                    sum_1000 += ascii_char_width_1000(ch, bold);
                } else if (ch as u32) >= 0x80 {
                    sum_1000 += unicode_char_width_1000(ch) as u32;
                }
            }
            return (sum_1000 as f32) * font_size_pt * 0.001
                + (spaces as f32) * extra_word_space_pt;
        };

        let upem = (face.units_per_em().max(1)) as f32;
        let kern_scale = 1000.0 / upem;
        let chars: Vec<char> = text
            .chars()
            .filter_map(|ch| {
                if ch == '\u{2007}' {
                    None
                } else if ch == '\u{00A0}' {
                    Some(' ')
                } else if (ch as u32) < 0x20 {
                    None
                } else {
                    Some(ch)
                }
            })
            .collect();
        let mut total_1000 = 0i32;
        let mut spaces = 0usize;
        let mut prev_gid = 0u16;

        for (idx, &ch) in chars.iter().enumerate() {
            if ch == ' ' {
                spaces += 1;
            }
            let gid = face.glyph_id(ch);
            let w1000 = if gid != 0 {
                face_gid_width_1000(&face, gid)
            } else if let Some(ref reg) = self.registry {
                reg.resolve_char_fallback(0, ch)
                    .and_then(|(fb_id, fb_gid)| {
                        reg.face(fb_id).map(|fb| face_gid_width_1000(fb, fb_gid))
                    })
                    .unwrap_or_else(|| default_char_width_1000(ch, bold))
            } else {
                default_char_width_1000(ch, bold)
            };
            total_1000 += w1000 as i32;
            if idx > 0 && prev_gid != 0 && gid != 0 {
                let kern = face.pair_kerning_units(prev_gid, gid);
                if kern != 0 {
                    total_1000 += ((kern as f32) * kern_scale).round() as i32;
                }
            }
            prev_gid = gid;
        }
        (total_1000.max(0) as f32) * font_size_pt * 0.001 + (spaces as f32) * extra_word_space_pt
    }

    fn cid_width_1000(&self, cid: u16, bold: bool, ch: char) -> u32 {
        let idx = (cid as usize).saturating_sub(1);
        let width = if bold {
            self.cid_bold_widths_1000.get(idx).copied()
        } else {
            self.cid_widths_1000.get(idx).map(|p| p.1)
        };
        width.unwrap_or_else(|| unicode_char_width_1000(ch)) as u32
    }

    pub fn segment_and_encode_text(
        &mut self,
        text: &str,
        bold: bool,
        italic: bool,
    ) -> Vec<PdfEncodedSpan> {
        let mut out: Vec<PdfEncodedSpan> = Vec::new();
        let mut cur_ascii = String::new();
        let mut cur_ascii_adv = 0u32;
        let mut cur_hex = String::new();
        let mut cur_cid_adv = 0u32;

        let ascii_slot = Base14FontSlot::select(bold, italic);
        let cid_res = if bold {
            CID_BOLD_RESOURCE
        } else {
            CID_REGULAR_RESOURCE
        };

        let flush_ascii = |buf: &mut String, adv: &mut u32, dst: &mut Vec<PdfEncodedSpan>| {
            if !buf.is_empty() {
                dst.push(PdfEncodedSpan::Ascii {
                    slot: ascii_slot,
                    literal: std::mem::take(buf),
                    advance_1000: *adv,
                });
                *adv = 0;
            }
        };
        let flush_cid = |buf: &mut String, adv: &mut u32, dst: &mut Vec<PdfEncodedSpan>| {
            if !buf.is_empty() {
                dst.push(PdfEncodedSpan::UnicodeCid {
                    resource_name: cid_res,
                    hex_cids: std::mem::take(buf),
                    advance_1000: *adv,
                });
                *adv = 0;
            }
        };

        for ch in text.chars() {
            if ch == '\u{2007}' {
                continue;
            }
            if ch == '\u{00A0}' {
                flush_cid(&mut cur_hex, &mut cur_cid_adv, &mut out);
                cur_ascii.push(' ');
                cur_ascii_adv += 310;
                continue;
            }
            if (ch as u32) < 0x20 {
                continue;
            }
            if (0x20..=0x7E).contains(&(ch as u32)) {
                flush_cid(&mut cur_hex, &mut cur_cid_adv, &mut out);
                cur_ascii.push(ch);
                cur_ascii_adv += ascii_char_width_1000(ch, bold);
            } else {
                flush_ascii(&mut cur_ascii, &mut cur_ascii_adv, &mut out);
                let cid = self.intern_unicode_char(ch);
                let w = self.cid_width_1000(cid, bold, ch);
                let _ = write!(cur_hex, "{:04X}", cid);
                cur_cid_adv += w;
            }
        }

        flush_ascii(&mut cur_ascii, &mut cur_ascii_adv, &mut out);
        flush_cid(&mut cur_hex, &mut cur_cid_adv, &mut out);
        out
    }

    pub fn build_tounicode_cmap_bytes(&self) -> Vec<u8> {
        let entries: Vec<(u16, String)> = self
            .cid_to_char
            .iter()
            .map(|&(cid, ch)| (cid, ch.to_string()))
            .collect();
        build_tounicode_cmap_from_entries(&entries)
    }

    pub fn build_cid_to_gid_map_bytes(&self) -> Vec<u8> {
        let cids: Vec<u16> = self.cid_to_char.iter().map(|&(cid, _)| cid).collect();
        build_cid_to_gid_map_from_cids(&cids)
    }

    pub fn build_subset_truetype_sfnt(
        &self,
        injected_ttf: Option<&[u8]>,
        budget: &SecurityBudget,
    ) -> (Vec<u8>, Vec<(u16, u16)>) {
        if budget.validate().is_err() {
            return (Vec::new(), Vec::new());
        }
        let active_face = injected_ttf
            .and_then(|raw| face_from_bytes(Arc::new(raw.to_vec()), "Regular", budget))
            .or_else(|| self.injected_face.clone())
            .or_else(|| FontRegistry::discover_default_unicode_face(budget));
        self.build_subset_sfnt_from_face(active_face.as_ref(), false)
    }

    /// Builds the bold TrueType subset with the same CID order as the regular subset.
    ///
    /// Uses the resolved bold face; when none exists the regular outlines are reused under the
    /// bold subset name and [`Self::bold_is_synthetic`] tells the content stream to stroke them.
    pub fn build_bold_subset_truetype_sfnt(
        &self,
        budget: &SecurityBudget,
    ) -> (Vec<u8>, Vec<(u16, u16)>) {
        if budget.validate().is_err() {
            return (Vec::new(), Vec::new());
        }
        let active_face = self
            .bold_face
            .clone()
            .or_else(|| self.injected_face.clone())
            .or_else(|| FontRegistry::discover_default_unicode_face(budget));
        self.build_subset_sfnt_from_face(active_face.as_ref(), true)
    }

    fn build_subset_sfnt_from_face(
        &self,
        active_face: Option<&FontFace>,
        bold: bool,
    ) -> (Vec<u8>, Vec<(u16, u16)>) {
        let entries: Vec<(u16, SlotGlyphEntry)> = self
            .cid_to_char
            .iter()
            .map(|&(cid, ch)| {
                (
                    cid,
                    SlotGlyphEntry {
                        unicode: ch.to_string(),
                        source_char: Some(ch),
                        gid_override: None,
                        width_1000: unicode_char_width_1000(ch),
                        fallback_face_id: None,
                    },
                )
            })
            .collect();
        let family_name = if bold {
            SUBSET_FAMILY_BOLD
        } else {
            SUBSET_FAMILY_REGULAR
        };
        let (sfnt, widths, _) = build_sfnt_from_entries(
            &entries,
            active_face,
            self.registry.as_ref(),
            family_name,
            bold,
            false,
        );
        (sfnt, widths)
    }

    pub fn register_pdf_font_resources(
        &self,
        doc: &mut PdfDocumentBuilder,
        embedded_ttf: Option<&[u8]>,
        budget: &SecurityBudget,
    ) -> Result<Vec<(String, PdfValue)>, PdfError> {
        budget.validate()?;
        let mut font_entries: Vec<(String, PdfValue)> =
            Vec::with_capacity(4 + self.embedded_slots.len().max(2));

        for slot in [
            Base14FontSlot::HelveticaRegular,
            Base14FontSlot::HelveticaBold,
            Base14FontSlot::HelveticaOblique,
            Base14FontSlot::HelveticaBoldOblique,
        ] {
            let f_id = doc.add_value(
                PdfValue::Dict(vec![
                    ("Type".to_string(), PdfValue::name("Font")),
                    ("Subtype".to_string(), PdfValue::name("Type1")),
                    (
                        "BaseFont".to_string(),
                        PdfValue::name(slot.postscript_name()),
                    ),
                    ("Encoding".to_string(), PdfValue::name("WinAnsiEncoding")),
                ]),
                budget,
            )?;
            font_entries.push((slot.resource_name().to_string(), PdfValue::Ref(f_id)));
        }

        if !self.embedded_slots.is_empty() {
            for (slot_idx, slot) in self.embedded_slots.iter().enumerate() {
                if slot.used_glyphs.is_empty() {
                    continue;
                }
                let entries: Vec<(u16, SlotGlyphEntry)> = slot
                    .used_glyphs
                    .iter()
                    .map(|(&cid, e)| (cid, e.clone()))
                    .collect();
                let cmap_pairs: Vec<(u16, String)> = entries
                    .iter()
                    .map(|(cid, e)| (*cid, e.unicode.clone()))
                    .collect();
                let cmap_bytes = build_tounicode_cmap_from_entries(&cmap_pairs);
                let cmap_id = doc.add_stream(Vec::new(), cmap_bytes, false, budget)?;

                let cids: Vec<u16> = entries.iter().map(|(cid, _)| *cid).collect();
                let cid_to_gid_bytes = build_cid_to_gid_map_from_cids(&cids);
                let cid_to_gid_id = doc.add_stream(Vec::new(), cid_to_gid_bytes, false, budget)?;

                let (subset_sfnt, resolved_widths, metrics) = build_sfnt_from_entries(
                    &entries,
                    Some(&slot.face),
                    self.registry.as_ref(),
                    &slot.ps_base_name,
                    slot.bold,
                    slot.italic,
                );

                let tag = subset_tag_for_index(slot_idx);
                let ps_name = format!("{}+{}", tag, slot.ps_base_name);
                let salt = FONT_FILE2_SLOT_BASE_SALT
                    ^ ((slot_idx as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
                let sfnt_uncomp_len = subset_sfnt.len() as i64;
                let font_file2_id: PdfObjId = doc.add_deduped_stream(
                    salt,
                    vec![("Length1".to_string(), PdfValue::Int(sfnt_uncomp_len))],
                    subset_sfnt,
                    true,
                    budget,
                )?;

                let w_array = build_pdf_w_array(&resolved_widths);
                let weight: i64 = if slot.bold { 700 } else { 400 };
                let stem_v: i64 = if slot.bold { 136 } else { 88 };
                let italic_angle: i64 = if slot.italic || slot.face.is_italic() {
                    -12
                } else {
                    0
                };
                let flags: i64 = if italic_angle != 0 { 68 } else { 4 };

                let desc_id = doc.add_value(
                    PdfValue::Dict(vec![
                        ("Type".to_string(), PdfValue::name("FontDescriptor")),
                        ("FontName".to_string(), PdfValue::name(&ps_name)),
                        ("Flags".to_string(), PdfValue::Int(flags)),
                        (
                            "FontBBox".to_string(),
                            PdfValue::rect(
                                metrics.x_min as f32,
                                metrics.y_min as f32,
                                metrics.x_max as f32,
                                metrics.y_max as f32,
                            ),
                        ),
                        ("ItalicAngle".to_string(), PdfValue::Int(italic_angle)),
                        ("Ascent".to_string(), PdfValue::Int(metrics.ascent as i64)),
                        ("Descent".to_string(), PdfValue::Int(metrics.descent as i64)),
                        (
                            "CapHeight".to_string(),
                            PdfValue::Int(metrics.cap_height as i64),
                        ),
                        ("StemV".to_string(), PdfValue::Int(stem_v)),
                        ("FontWeight".to_string(), PdfValue::Int(weight)),
                        ("FontFile2".to_string(), PdfValue::Ref(font_file2_id)),
                    ]),
                    budget,
                )?;

                let cid_font_id = doc.add_value(
                    PdfValue::Dict(vec![
                        ("Type".to_string(), PdfValue::name("Font")),
                        ("Subtype".to_string(), PdfValue::name("CIDFontType2")),
                        ("BaseFont".to_string(), PdfValue::name(&ps_name)),
                        (
                            "CIDSystemInfo".to_string(),
                            PdfValue::Dict(vec![
                                (
                                    "Registry".to_string(),
                                    PdfValue::LiteralStr("Adobe".to_string()),
                                ),
                                (
                                    "Ordering".to_string(),
                                    PdfValue::LiteralStr("Identity".to_string()),
                                ),
                                ("Supplement".to_string(), PdfValue::Int(0)),
                            ]),
                        ),
                        ("FontDescriptor".to_string(), PdfValue::Ref(desc_id)),
                        ("DW".to_string(), PdfValue::Int(1000)),
                        ("W".to_string(), PdfValue::Array(w_array)),
                        ("CIDToGIDMap".to_string(), PdfValue::Ref(cid_to_gid_id)),
                    ]),
                    budget,
                )?;

                let type0_id = doc.add_value(
                    PdfValue::Dict(vec![
                        ("Type".to_string(), PdfValue::name("Font")),
                        ("Subtype".to_string(), PdfValue::name("Type0")),
                        ("BaseFont".to_string(), PdfValue::name(&ps_name)),
                        ("Encoding".to_string(), PdfValue::name("Identity-H")),
                        (
                            "DescendantFonts".to_string(),
                            PdfValue::Array(vec![PdfValue::Ref(cid_font_id)]),
                        ),
                        ("ToUnicode".to_string(), PdfValue::Ref(cmap_id)),
                    ]),
                    budget,
                )?;
                font_entries.push((slot.resource_name.clone(), PdfValue::Ref(type0_id)));
            }
            return Ok(font_entries);
        }

        if !self.cid_to_char.is_empty() {
            let cmap_bytes = self.build_tounicode_cmap_bytes();
            let cmap_id = doc.add_stream(Vec::new(), cmap_bytes, false, budget)?;

            let regular_subset = self.build_subset_truetype_sfnt(embedded_ttf, budget);
            let bold_subset = self.build_bold_subset_truetype_sfnt(budget);

            let cid_to_gid_bytes = self.build_cid_to_gid_map_bytes();
            let cid_to_gid_id = doc.add_stream(Vec::new(), cid_to_gid_bytes, false, budget)?;

            for (res_name, ps_name, stem_v, weight, salt, (subset_sfnt, resolved_widths)) in [
                (
                    CID_REGULAR_RESOURCE,
                    "PGX2AA+PGX2SubsetGothic-Regular",
                    88i64,
                    400i64,
                    FONT_FILE2_REGULAR_SALT,
                    regular_subset,
                ),
                (
                    CID_BOLD_RESOURCE,
                    "PGX2AB+PGX2SubsetGothic-Bold",
                    136i64,
                    700i64,
                    FONT_FILE2_BOLD_SALT,
                    bold_subset,
                ),
            ] {
                let sfnt_uncomp_len = subset_sfnt.len() as i64;
                let font_file2_id: PdfObjId = doc.add_deduped_stream(
                    salt,
                    vec![("Length1".to_string(), PdfValue::Int(sfnt_uncomp_len))],
                    subset_sfnt,
                    true,
                    budget,
                )?;
                let w_array = build_pdf_w_array(&resolved_widths);
                let desc_entries = vec![
                    ("Type".to_string(), PdfValue::name("FontDescriptor")),
                    ("FontName".to_string(), PdfValue::name(ps_name)),
                    ("Flags".to_string(), PdfValue::Int(4)),
                    (
                        "FontBBox".to_string(),
                        PdfValue::rect(-100.0, -250.0, 1050.0, 950.0),
                    ),
                    ("ItalicAngle".to_string(), PdfValue::Int(0)),
                    ("Ascent".to_string(), PdfValue::Int(840)),
                    ("Descent".to_string(), PdfValue::Int(-180)),
                    ("CapHeight".to_string(), PdfValue::Int(720)),
                    ("StemV".to_string(), PdfValue::Int(stem_v)),
                    ("FontWeight".to_string(), PdfValue::Int(weight)),
                    ("FontFile2".to_string(), PdfValue::Ref(font_file2_id)),
                ];
                let desc_id = doc.add_value(PdfValue::Dict(desc_entries), budget)?;

                let cid_font_id = doc.add_value(
                    PdfValue::Dict(vec![
                        ("Type".to_string(), PdfValue::name("Font")),
                        ("Subtype".to_string(), PdfValue::name("CIDFontType2")),
                        ("BaseFont".to_string(), PdfValue::name(ps_name)),
                        (
                            "CIDSystemInfo".to_string(),
                            PdfValue::Dict(vec![
                                (
                                    "Registry".to_string(),
                                    PdfValue::LiteralStr("Adobe".to_string()),
                                ),
                                (
                                    "Ordering".to_string(),
                                    PdfValue::LiteralStr("Identity".to_string()),
                                ),
                                ("Supplement".to_string(), PdfValue::Int(0)),
                            ]),
                        ),
                        ("FontDescriptor".to_string(), PdfValue::Ref(desc_id)),
                        ("DW".to_string(), PdfValue::Int(940)),
                        ("W".to_string(), PdfValue::Array(w_array)),
                        ("CIDToGIDMap".to_string(), PdfValue::Ref(cid_to_gid_id)),
                    ]),
                    budget,
                )?;

                let type0_id = doc.add_value(
                    PdfValue::Dict(vec![
                        ("Type".to_string(), PdfValue::name("Font")),
                        ("Subtype".to_string(), PdfValue::name("Type0")),
                        ("BaseFont".to_string(), PdfValue::name(ps_name)),
                        ("Encoding".to_string(), PdfValue::name("Identity-H")),
                        (
                            "DescendantFonts".to_string(),
                            PdfValue::Array(vec![PdfValue::Ref(cid_font_id)]),
                        ),
                        ("ToUnicode".to_string(), PdfValue::Ref(cmap_id)),
                    ]),
                    budget,
                )?;
                font_entries.push((res_name.to_string(), PdfValue::Ref(type0_id)));
            }
        }

        Ok(font_entries)
    }
}

/// Scaled 1000-UPEM vertical/bbox metrics extracted for a subset `/FontDescriptor`.
#[derive(Debug, Clone, Copy)]
struct SubsetFontMetrics {
    ascent: i16,
    descent: i16,
    cap_height: i16,
    x_min: i16,
    y_min: i16,
    x_max: i16,
    y_max: i16,
}

impl Default for SubsetFontMetrics {
    fn default() -> Self {
        Self {
            ascent: 840,
            descent: -180,
            cap_height: 720,
            x_min: -100,
            y_min: -250,
            x_max: 1050,
            y_max: 950,
        }
    }
}

/// Builds a compact PDF `/W` array grouping consecutive CIDs into `[c [w1 w2 ...]]` runs.
fn build_pdf_w_array(resolved_widths: &[(u16, u16)]) -> Vec<PdfValue> {
    let mut w_array: Vec<PdfValue> = Vec::with_capacity(resolved_widths.len() * 2);
    let mut idx = 0usize;
    while idx < resolved_widths.len() {
        let start_cid = resolved_widths[idx].0;
        let mut run = vec![PdfValue::Int(resolved_widths[idx].1 as i64)];
        let mut prev_cid = start_cid;
        idx += 1;
        while idx < resolved_widths.len() && resolved_widths[idx].0 == prev_cid.saturating_add(1) {
            prev_cid = resolved_widths[idx].0;
            run.push(PdfValue::Int(resolved_widths[idx].1 as i64));
            idx += 1;
        }
        w_array.push(PdfValue::Int(start_cid as i64));
        w_array.push(PdfValue::Array(run));
    }
    w_array
}

/// Builds a PDF `/ToUnicode` CMap stream from `(cid, unicode_str)` pairs (supports multi-char ligatures).
fn build_tounicode_cmap_from_entries(entries: &[(u16, String)]) -> Vec<u8> {
    let mut s = String::with_capacity(512 + entries.len() * 24);
    s.push_str("/CIDInit /ProcSet findresource begin\n");
    s.push_str("12 dict begin\n");
    s.push_str("begincmap\n");
    s.push_str("/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n");
    s.push_str("/CMapName /Adobe-Identity-UCS def\n");
    s.push_str("/CMapType 2 def\n");
    s.push_str("1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n");

    for chunk in entries.chunks(100) {
        let _ = writeln!(s, "{} beginbfchar", chunk.len());
        for (cid, text) in chunk {
            let _ = write!(s, "<{:04X}> <", cid);
            for unit in text.encode_utf16() {
                let _ = write!(s, "{:04X}", unit);
            }
            s.push_str(">\n");
        }
        s.push_str("endbfchar\n");
    }

    s.push_str("endcmap\n");
    s.push_str("CMapName currentdict /CMap defineresource pop\n");
    s.push_str("end\nend\n");
    s.into_bytes()
}

/// Builds a big-endian 16-bit `/CIDToGIDMap` stream mapping each `cid` to sequential subset GID `1..=K`.
fn build_cid_to_gid_map_from_cids(cids: &[u16]) -> Vec<u8> {
    let max_cid = cids.iter().copied().max().unwrap_or(0) as usize;
    let mut map_bytes = vec![0u8; (max_cid + 1) * 2];
    for (slot_idx, &cid) in cids.iter().enumerate() {
        let subset_gid = ((slot_idx + 1).min(65534)) as u16;
        let off = (cid as usize) * 2;
        if off + 2 <= map_bytes.len() {
            map_bytes[off..off + 2].copy_from_slice(&subset_gid.to_be_bytes());
        }
    }
    map_bytes
}

/// Assembles a standalone TrueType SFNT binary containing exactly the used glyphs for one slot.
fn build_sfnt_from_entries(
    entries: &[(u16, SlotGlyphEntry)],
    active_face: Option<&FontFace>,
    registry: Option<&FontRegistry>,
    ps_family: &str,
    bold: bool,
    italic: bool,
) -> (Vec<u8>, Vec<(u16, u16)>, SubsetFontMetrics) {
    let sys_reg = FontRegistry::shared_system_defaults();
    let num_glyphs = (entries.len() + 1).min(65535);
    let mut glyf_buf: Vec<u8> = Vec::with_capacity(num_glyphs * 96);
    let mut loca_offsets: Vec<u32> = Vec::with_capacity(num_glyphs + 1);
    let mut hmtx_buf: Vec<u8> = Vec::with_capacity(num_glyphs * 4);
    let mut resolved_widths: Vec<(u16, u16)> = Vec::with_capacity(entries.len());
    let mut cmap_pairs: Vec<(u16, char)> = Vec::with_capacity(entries.len());
    let mut max_points: u16 = 4;
    let mut max_contours: u16 = 1;

    let metrics = active_face
        .map(|face| {
            let upem = (face.units_per_em().max(1)) as f32;
            let s = 1000.0 / upem;
            let asc = ((face.hhea.ascender as f32) * s)
                .round()
                .clamp(500.0, 1200.0) as i16;
            let desc = ((face.hhea.descender as f32) * s)
                .round()
                .clamp(-500.0, -80.0) as i16;
            let cap = ((asc as f32) * 0.85).round().clamp(500.0, 950.0) as i16;
            SubsetFontMetrics {
                ascent: asc,
                descent: desc,
                cap_height: cap,
                x_min: -150,
                y_min: desc.min(-250),
                x_max: 1150,
                y_max: asc.max(950),
            }
        })
        .unwrap_or_default();

    loca_offsets.push(0);
    let notdef_glyf = encode_simple_truetype_glyph(&[rect_contour(80, 0, 520, 720)]);
    glyf_buf.extend_from_slice(&notdef_glyf);
    while !glyf_buf.len().is_multiple_of(4) {
        glyf_buf.push(0);
    }
    loca_offsets.push(glyf_buf.len() as u32);
    hmtx_buf.extend_from_slice(&600u16.to_be_bytes());
    hmtx_buf.extend_from_slice(&80i16.to_be_bytes());

    type ExtractedContours = (Vec<Vec<(i16, i16, bool)>>, u16);

    let extract_gid = |face: &FontFace, real_gid: u16, is_ws: bool| -> Option<ExtractedContours> {
        if real_gid == 0 {
            return None;
        }
        let upem = (face.units_per_em().max(1)) as f32;
        let scale = 1000.0 / upem;
        let adv1000 = face_gid_width_1000(face, real_gid);
        if is_ws {
            return Some((Vec::new(), adv1000));
        }
        if let Ok(design) = face.extract_design_outline(real_gid) {
            let contours = convert_design_outline_to_tt_contours(&design, scale);
            if !contours.is_empty() {
                return Some((contours, adv1000));
            }
        }
        None
    };

    for (slot_pos, (cid, entry)) in entries.iter().enumerate() {
        let ch_opt = entry.source_char;
        let is_ws = ch_opt.is_some_and(char::is_whitespace);
        if let Some(ch) = ch_opt {
            cmap_pairs.push(((slot_pos + 1).min(65534) as u16, ch));
        }

        let mut used_real: Option<ExtractedContours> = None;
        if let Some(face) = active_face {
            let real_gid = entry
                .gid_override
                .unwrap_or_else(|| ch_opt.map(|c| face.glyph_id(c)).unwrap_or(0));
            used_real = extract_gid(face, real_gid, is_ws);
        }
        if used_real.is_none() {
            if let (Some(reg), Some(fb_id), Some(ch)) = (registry, entry.fallback_face_id, ch_opt) {
                if let Some(fb_face) = reg.face(fb_id) {
                    used_real = extract_gid(fb_face, fb_face.glyph_id(ch), is_ws);
                }
            }
        }
        if used_real.is_none() {
            if let Some(ch) = ch_opt {
                if let Some((fb_id, _)) = sys_reg.resolve_char_fallback(0, ch) {
                    if let Some(fb_face) = sys_reg.face(fb_id) {
                        used_real = extract_gid(fb_face, fb_face.glyph_id(ch), is_ws);
                    }
                }
            }
        }

        let (contours, adv_w) = match used_real {
            Some(pair) => pair,
            None => match ch_opt {
                Some(ch) if ch.is_whitespace() => (Vec::new(), entry.width_1000.max(200)),
                Some(ch) => {
                    let w = default_char_width_1000(ch, bold);
                    (synthesize_procedural_unicode_contours(ch, w), w)
                }
                None => (Vec::new(), entry.width_1000),
            },
        };
        resolved_widths.push((*cid, adv_w));

        let lsb = contours
            .iter()
            .flat_map(|c| c.iter().map(|p| p.0))
            .min()
            .unwrap_or(0);
        if !contours.is_empty() {
            let pts_cnt: usize = contours.iter().map(|c| c.len()).sum();
            max_points = max_points.max(pts_cnt.min(65535) as u16);
            max_contours = max_contours.max(contours.len().min(65535) as u16);
            let gbytes = encode_simple_truetype_glyph(&contours);
            glyf_buf.extend_from_slice(&gbytes);
            while !glyf_buf.len().is_multiple_of(4) {
                glyf_buf.push(0);
            }
        }
        loca_offsets.push(glyf_buf.len() as u32);
        hmtx_buf.extend_from_slice(&adv_w.to_be_bytes());
        hmtx_buf.extend_from_slice(&lsb.to_be_bytes());
    }

    let mut loca_buf = Vec::with_capacity(loca_offsets.len() * 4);
    for &off in &loca_offsets {
        loca_buf.extend_from_slice(&off.to_be_bytes());
    }

    let mac_style: u16 = u16::from(bold) | (u16::from(italic) << 1);
    let mut head = vec![0u8; 54];
    head[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    head[4..8].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    head[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes());
    head[16..18].copy_from_slice(&0x000Bu16.to_be_bytes());
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    head[36..38].copy_from_slice(&metrics.x_min.to_be_bytes());
    head[38..40].copy_from_slice(&metrics.y_min.to_be_bytes());
    head[40..42].copy_from_slice(&metrics.x_max.to_be_bytes());
    head[42..44].copy_from_slice(&metrics.y_max.to_be_bytes());
    head[44..46].copy_from_slice(&mac_style.to_be_bytes());
    head[46..48].copy_from_slice(&8u16.to_be_bytes());
    head[48..50].copy_from_slice(&2i16.to_be_bytes());
    head[50..52].copy_from_slice(&1i16.to_be_bytes());

    let mut hhea = vec![0u8; 36];
    hhea[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    hhea[4..6].copy_from_slice(&metrics.ascent.to_be_bytes());
    hhea[6..8].copy_from_slice(&metrics.descent.to_be_bytes());
    hhea[8..10].copy_from_slice(&90i16.to_be_bytes());
    hhea[10..12].copy_from_slice(&1000u16.to_be_bytes());
    hhea[34..36].copy_from_slice(&(num_glyphs as u16).to_be_bytes());

    let mut maxp = vec![0u8; 32];
    maxp[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    maxp[4..6].copy_from_slice(&(num_glyphs as u16).to_be_bytes());
    maxp[6..8].copy_from_slice(&max_points.to_be_bytes());
    maxp[8..10].copy_from_slice(&max_contours.to_be_bytes());

    let mut post = vec![0u8; 32];
    post[0..4].copy_from_slice(&0x0003_0000u32.to_be_bytes());
    post[8..10].copy_from_slice(&(-100i16).to_be_bytes());
    post[10..12].copy_from_slice(&50i16.to_be_bytes());

    let fs_selection: u16 = match (bold, italic) {
        (true, true) => 0x0021,
        (true, false) => 0x0020,
        (false, true) => 0x0001,
        (false, false) => 0x0040,
    };
    let mut os2 = vec![0u8; 78];
    os2[0..2].copy_from_slice(&1u16.to_be_bytes());
    os2[2..4].copy_from_slice(&600i16.to_be_bytes());
    os2[4..6].copy_from_slice(&(if bold { 700u16 } else { 400u16 }).to_be_bytes());
    os2[6..8].copy_from_slice(&5u16.to_be_bytes());
    os2[62..64].copy_from_slice(&fs_selection.to_be_bytes());
    os2[68..70].copy_from_slice(&metrics.ascent.to_be_bytes());
    os2[70..72].copy_from_slice(&metrics.descent.to_be_bytes());
    os2[72..74].copy_from_slice(&90i16.to_be_bytes());
    os2[74..76].copy_from_slice(&(metrics.ascent.max(0) as u16).to_be_bytes());
    os2[76..78].copy_from_slice(&(metrics.descent.unsigned_abs()).to_be_bytes());

    let cmap = build_format12_cmap_from_gid_pairs(&cmap_pairs);
    let name = build_minimal_name_table(ps_family);

    let sfnt = assemble_sfnt_binary(
        vec![
            (SfntTag::HEAD, head),
            (SfntTag::HHEA, hhea),
            (SfntTag::MAXP, maxp),
            (SfntTag::OS2, os2),
            (SfntTag::NAME, name),
            (SfntTag::CMAP, cmap),
            (SfntTag::POST, post),
            (SfntTag::LOCA, loca_buf),
            (SfntTag::GLYF, glyf_buf),
            (SfntTag::HMTX, hmtx_buf),
        ],
        false,
    );
    (sfnt, resolved_widths, metrics)
}

#[inline]
fn default_char_width_1000(ch: char, bold: bool) -> u16 {
    if (0x20..=0x7E).contains(&(ch as u32)) {
        ascii_char_width_1000(ch, bold) as u16
    } else {
        unicode_char_width_1000(ch)
    }
}

type TtPoint = (i16, i16, bool);

fn rect_contour(x0: i16, y0: i16, x1: i16, y1: i16) -> Vec<TtPoint> {
    vec![
        (x0, y0, true),
        (x0, y1, true),
        (x1, y1, true),
        (x1, y0, true),
    ]
}

fn convert_design_outline_to_tt_contours(
    outline: &DesignGlyphOutline,
    scale: f32,
) -> Vec<Vec<TtPoint>> {
    let sp = |pt: DesignPoint| -> (i16, i16) {
        let sx = ((pt.x as f32) * scale).round().clamp(-4000.0, 4000.0) as i16;
        let sy = ((pt.y as f32) * scale).round().clamp(-4000.0, 4000.0) as i16;
        (sx, sy)
    };
    let mut contours: Vec<Vec<TtPoint>> = Vec::new();
    let mut cur: Vec<TtPoint> = Vec::new();
    let mut last_xy = (0i16, 0i16);

    for cmd in &outline.commands {
        match *cmd {
            DesignOutlineCmd::MoveTo(p) => {
                if cur.len() >= 3 {
                    contours.push(std::mem::take(&mut cur));
                } else {
                    cur.clear();
                }
                let xy = sp(p);
                cur.push((xy.0, xy.1, true));
                last_xy = xy;
            }
            DesignOutlineCmd::LineTo(p) => {
                let xy = sp(p);
                if xy != last_xy {
                    cur.push((xy.0, xy.1, true));
                    last_xy = xy;
                }
            }
            DesignOutlineCmd::QuadTo(c, p) => {
                let cxy = sp(c);
                let pxy = sp(p);
                cur.push((cxy.0, cxy.1, false));
                cur.push((pxy.0, pxy.1, true));
                last_xy = pxy;
            }
            DesignOutlineCmd::CubicTo(c1, c2, p) => {
                let p0 = last_xy;
                let k1 = sp(c1);
                let k2 = sp(c2);
                let p3 = sp(p);
                let q0 = (
                    (((p0.0 as i32) + k1.0 as i32 * 3) / 4) as i16,
                    (((p0.1 as i32) + k1.1 as i32 * 3) / 4) as i16,
                );
                let q1 = (
                    ((k2.0 as i32 * 3 + (p3.0 as i32)) / 4) as i16,
                    ((k2.1 as i32 * 3 + (p3.1 as i32)) / 4) as i16,
                );
                let mid = (
                    ((q0.0 as i32 + q1.0 as i32) / 2) as i16,
                    ((q0.1 as i32 + q1.1 as i32) / 2) as i16,
                );
                cur.push((q0.0, q0.1, false));
                cur.push((mid.0, mid.1, true));
                cur.push((q1.0, q1.1, false));
                cur.push((p3.0, p3.1, true));
                last_xy = p3;
            }
            DesignOutlineCmd::Close => {
                if cur.len() >= 3 {
                    contours.push(std::mem::take(&mut cur));
                } else {
                    cur.clear();
                }
            }
        }
    }
    if cur.len() >= 3 {
        contours.push(cur);
    }
    contours
}

fn synthesize_procedural_unicode_contours(ch: char, width_1000: u16) -> Vec<Vec<TtPoint>> {
    if ch.is_whitespace() {
        return Vec::new();
    }
    let w = (width_1000 as i16).clamp(240, 1000);
    let cp = ch as u32;
    let mut out = Vec::new();
    if (0xAC00..=0xD7A3).contains(&cp) {
        let s_idx = cp - 0xAC00;
        let cho = s_idx / (21 * 28);
        let jung = (s_idx / 28) % 21;
        let jong = s_idx % 28;
        let has_jong = jong != 0;
        let top_y = 760i16;
        let mid_y = if has_jong { 320i16 } else { 80i16 };

        out.push(rect_contour(90, top_y - 70, 440, top_y));
        if cho.is_multiple_of(2) {
            out.push(rect_contour(90, mid_y + 60, 165, top_y));
        } else {
            out.push(rect_contour(365, mid_y + 60, 440, top_y));
        }
        if jung < 9 {
            out.push(rect_contour(w - 190, mid_y, w - 110, top_y + 20));
            out.push(rect_contour(
                w - 190,
                (top_y + mid_y) / 2 - 35,
                w - 60,
                (top_y + mid_y) / 2 + 35,
            ));
        } else {
            out.push(rect_contour(80, mid_y, w - 80, mid_y + 70));
        }
        if has_jong {
            out.push(rect_contour(140, 40, w - 140, 110));
            out.push(rect_contour(140, 40, 215, 250));
            if jong % 2 == 1 {
                out.push(rect_contour(w - 215, 40, w - 140, 250));
            }
        }
        return out;
    }

    out.push(rect_contour(70, 70, w - 70, 145));
    out.push(rect_contour(70, 635, w - 70, 710));
    out.push(rect_contour(70, 70, 145, 710));
    out.push(rect_contour(w - 145, 70, w - 70, 710));
    if (cp & 1) != 0 {
        out.push(rect_contour(145, 355, w - 145, 425));
    }
    out
}

fn encode_simple_truetype_glyph(contours: &[Vec<TtPoint>]) -> Vec<u8> {
    if contours.is_empty() {
        return Vec::new();
    }
    let mut x_min = i16::MAX;
    let mut y_min = i16::MAX;
    let mut x_max = i16::MIN;
    let mut y_max = i16::MIN;
    let mut end_pts: Vec<u16> = Vec::with_capacity(contours.len());
    let mut all_pts: Vec<TtPoint> = Vec::new();

    for c in contours {
        if c.is_empty() {
            continue;
        }
        for &(x, y, on) in c {
            x_min = x_min.min(x);
            y_min = y_min.min(y);
            x_max = x_max.max(x);
            y_max = y_max.max(y);
            all_pts.push((x, y, on));
        }
        end_pts.push((all_pts.len() - 1) as u16);
    }
    if all_pts.is_empty() {
        return Vec::new();
    }

    let mut out = Vec::with_capacity(12 + end_pts.len() * 2 + all_pts.len() * 5);
    out.extend_from_slice(&(end_pts.len() as i16).to_be_bytes());
    out.extend_from_slice(&x_min.to_be_bytes());
    out.extend_from_slice(&y_min.to_be_bytes());
    out.extend_from_slice(&x_max.to_be_bytes());
    out.extend_from_slice(&y_max.to_be_bytes());
    for &ep in &end_pts {
        out.extend_from_slice(&ep.to_be_bytes());
    }
    out.extend_from_slice(&0u16.to_be_bytes());

    for &(_, _, on) in &all_pts {
        out.push(if on { 0x01 } else { 0x00 });
    }
    let mut prev_x = 0i16;
    for &(x, _, _) in &all_pts {
        let dx = x.wrapping_sub(prev_x);
        out.extend_from_slice(&dx.to_be_bytes());
        prev_x = x;
    }
    let mut prev_y = 0i16;
    for &(_, y, _) in &all_pts {
        let dy = y.wrapping_sub(prev_y);
        out.extend_from_slice(&dy.to_be_bytes());
        prev_y = y;
    }
    out
}

fn build_format12_cmap_from_gid_pairs(gid_to_char: &[(u16, char)]) -> Vec<u8> {
    let mut sorted: Vec<(u32, u32)> = gid_to_char
        .iter()
        .map(|&(gid, ch)| (ch as u32, gid as u32))
        .collect();
    sorted.sort_unstable_by_key(|p| p.0);
    sorted.dedup_by_key(|p| p.0);

    let mut sub = Vec::with_capacity(16 + sorted.len() * 12);
    sub.extend_from_slice(&12u16.to_be_bytes());
    sub.extend_from_slice(&0u16.to_be_bytes());
    let byte_len = (16 + sorted.len() * 12) as u32;
    sub.extend_from_slice(&byte_len.to_be_bytes());
    sub.extend_from_slice(&0u32.to_be_bytes());
    sub.extend_from_slice(&(sorted.len() as u32).to_be_bytes());
    for (cp, gid) in sorted {
        sub.extend_from_slice(&cp.to_be_bytes());
        sub.extend_from_slice(&cp.to_be_bytes());
        sub.extend_from_slice(&gid.to_be_bytes());
    }

    let mut cmap = Vec::with_capacity(12 + sub.len());
    cmap.extend_from_slice(&0u16.to_be_bytes());
    cmap.extend_from_slice(&1u16.to_be_bytes());
    cmap.extend_from_slice(&3u16.to_be_bytes());
    cmap.extend_from_slice(&10u16.to_be_bytes());
    cmap.extend_from_slice(&12u32.to_be_bytes());
    cmap.extend_from_slice(&sub);
    cmap
}

fn build_minimal_name_table(ps_family: &str) -> Vec<u8> {
    let utf16_bytes: Vec<u8> = ps_family
        .encode_utf16()
        .flat_map(|u| u.to_be_bytes())
        .collect();
    let name_ids = [1u16, 2, 4, 6];
    let mut tbl = Vec::with_capacity(6 + name_ids.len() * 12 + utf16_bytes.len());
    tbl.extend_from_slice(&0u16.to_be_bytes());
    tbl.extend_from_slice(&(name_ids.len() as u16).to_be_bytes());
    tbl.extend_from_slice(&((6 + name_ids.len() * 12) as u16).to_be_bytes());
    for &nid in &name_ids {
        tbl.extend_from_slice(&3u16.to_be_bytes());
        tbl.extend_from_slice(&1u16.to_be_bytes());
        tbl.extend_from_slice(&0x0409u16.to_be_bytes());
        tbl.extend_from_slice(&nid.to_be_bytes());
        tbl.extend_from_slice(&(utf16_bytes.len() as u16).to_be_bytes());
        tbl.extend_from_slice(&0u16.to_be_bytes());
    }
    tbl.extend_from_slice(&utf16_bytes);
    tbl
}

#[inline]
pub fn ascii_char_width_1000(ch: char, bold: bool) -> u32 {
    let base = match ch {
        ' ' => 278,
        'i' | 'l' | '!' | '.' | ',' | ':' | ';' | '|' | '\'' => 278,
        'I' | 'j' | 'f' | 't' | '(' | ')' | '[' | ']' => 333,
        'r' | '-' => 389,
        's' | 'c' | 'z' | 'v' | 'x' | 'y' | 'k' => 500,
        'a' | 'b' | 'd' | 'e' | 'g' | 'h' | 'n' | 'o' | 'p' | 'q' | 'u' | '0'..='9' => 556,
        'm' | 'w' => 778,
        'M' | 'W' => 889,
        'A'..='Z' => 667,
        _ => 556,
    };
    if bold && ch != ' ' {
        base + 34
    } else {
        base
    }
}

#[inline]
pub fn unicode_char_width_1000(ch: char) -> u16 {
    let u = ch as u32;
    if (0xAC00..=0xD7A3).contains(&u) || (0x3130..=0x318F).contains(&u) {
        920
    } else if (0x3000..=0x9FFF).contains(&u)
        || (0xF900..=0xFAFF).contains(&u)
        || (0xFF01..=0xFF60).contains(&u)
    {
        1000
    } else if u >= 0x1F300 {
        1050
    } else if (0x2000..=0x206F).contains(&u) {
        480
    } else if (0x2190..=0x23FF).contains(&u) || (0x2200..=0x22FF).contains(&u) {
        640
    } else {
        580
    }
}
