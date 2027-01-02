#![forbid(unsafe_code)]

//! Per-family TrueType CIDFontType2 subsetting, `/ToUnicode` CMap generation,
//! Base14 fallback metrics, and GPOS/kern `TJ` glyph-run encoding.

use crate::objects::{PdfDocumentBuilder, PdfError, PdfObjId, PdfValue};
use pgx2_contracts::{Q26Pt, SecurityBudget};
use pgx2_font::{
    assemble_sfnt_binary, substitute_font_metrics, DesignGlyphOutline, DesignOutlineCmd,
    DesignPoint, FontFace, FontRegistry, SfntTag,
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

/// Lightweight face backing stored in an [`EmbeddedFontSlot`] to avoid deep-cloning `FontFace`.
#[derive(Debug, Clone)]
enum SlotFaceSource {
    Registry(usize),
    Owned(Arc<FontFace>),
}

/// Embedded TrueType CIDFontType2 subset slot for a `(family, bold, italic)` variant.
#[derive(Debug, Clone)]
struct EmbeddedFontSlot {
    resource_name: String,
    ps_base_name: String,
    face_source: SlotFaceSource,
    bold: bool,
    italic: bool,
    synthetic_bold: bool,
    synthetic_italic: bool,
    used_glyphs: BTreeMap<u16, SlotGlyphEntry>,
}

/// Document-wide PDF font registry managing per-family TrueType CID subsets and Base14 fallback.
#[derive(Debug, Clone)]
pub struct PdfFontTable {
    char_to_cid: BTreeMap<char, u16>,
    cid_to_char: Vec<(u16, char)>,
    cid_widths_1000: Vec<(u16, u16)>,
    cid_bold_widths_1000: Vec<u16>,
    injected_face: Option<Arc<FontFace>>,
    bold_face: Option<Arc<FontFace>>,
    italic_face: Option<Arc<FontFace>>,
    bold_italic_face: Option<Arc<FontFace>>,
    host_injected: bool,
    registry: Option<FontRegistry>,
    ascii_global_cid: [u16; 128],
    global_cid_map: BTreeMap<CidKey, u16>,
    next_global_cid: u16,
    slot_lookup: BTreeMap<EmbeddedFontKey, usize>,
    embedded_slots: Vec<EmbeddedFontSlot>,
}

impl Default for PdfFontTable {
    fn default() -> Self {
        Self {
            char_to_cid: BTreeMap::new(),
            cid_to_char: Vec::new(),
            cid_widths_1000: Vec::new(),
            cid_bold_widths_1000: Vec::new(),
            injected_face: None,
            bold_face: None,
            italic_face: None,
            bold_italic_face: None,
            host_injected: false,
            registry: None,
            ascii_global_cid: [0; 128],
            global_cid_map: BTreeMap::new(),
            next_global_cid: 0,
            slot_lookup: BTreeMap::new(),
            embedded_slots: Vec::new(),
        }
    }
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

/// Zero-allocation monotonic UTF-16 cluster slicer over a single line's UTF-8 text.
struct Utf16ClusterSlicer<'a> {
    text: &'a str,
    cur_u16: usize,
    cur_byte: usize,
}

impl<'a> Utf16ClusterSlicer<'a> {
    #[inline]
    fn new(text: &'a str) -> Self {
        Self {
            text,
            cur_u16: 0,
            cur_byte: 0,
        }
    }

    fn slice(&mut self, rel_u16_start: u32, rel_u16_len: u16) -> &'a str {
        if rel_u16_len == 0 {
            return "";
        }
        let start = rel_u16_start as usize;
        let end = start.saturating_add(rel_u16_len as usize);
        if start < self.cur_u16 {
            self.cur_u16 = 0;
            self.cur_byte = 0;
        }
        let mut u16_pos = self.cur_u16;
        let mut byte_pos = self.cur_byte;
        let mut match_start: Option<usize> = None;
        let mut match_end = 0usize;
        for ch in self.text[byte_pos..].chars() {
            let len_u16 = ch.len_utf16();
            let len_u8 = ch.len_utf8();
            let next_u16 = u16_pos + len_u16;
            if next_u16 > start && u16_pos < end {
                if match_start.is_none() {
                    match_start = Some(byte_pos);
                    self.cur_u16 = u16_pos;
                    self.cur_byte = byte_pos;
                }
                match_end = byte_pos + len_u8;
            }
            u16_pos = next_u16;
            byte_pos += len_u8;
            if u16_pos >= end {
                break;
            }
        }
        match match_start {
            Some(s) => &self.text[s..match_end],
            None => "",
        }
    }
}

/// Appends 4 uppercase hexadecimal ASCII digits for `val` directly into `out`.
#[inline]
fn push_hex_u16(out: &mut String, val: u16) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let bytes = [
        HEX[((val >> 12) & 0xF) as usize],
        HEX[((val >> 8) & 0xF) as usize],
        HEX[((val >> 4) & 0xF) as usize],
        HEX[(val & 0xF) as usize],
    ];
    if let Ok(s) = std::str::from_utf8(&bytes) {
        out.push_str(s);
    }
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
        Self::for_scene_internal(None, None, None, regular_ttf, bold_ttf, true, budget)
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
        Self::for_scene_internal(
            scene_registry,
            scene_regular,
            scene_bold,
            regular_ttf,
            bold_ttf,
            false,
            budget,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn for_scene_internal(
        scene_registry: Option<&FontRegistry>,
        scene_regular: Option<&FontFace>,
        scene_bold: Option<&FontFace>,
        regular_ttf: Option<&[u8]>,
        bold_ttf: Option<&[u8]>,
        eager_legacy_faces: bool,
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

        let need_fallback_faces = host_injected || eager_legacy_faces || registry.is_none();

        let bold_face = if need_fallback_faces {
            resolve_bold_face(
                regular_arc.as_ref(),
                bold_ttf,
                injected_regular.is_some(),
                budget,
            )
            .map(Arc::new)
        } else {
            None
        };
        let italic_face = if injected_regular.is_some() {
            regular_arc
                .as_ref()
                .and_then(|arc| FontFace::from_arc_matching(Arc::clone(arc), "Italic", budget).ok())
                .filter(|f| f.is_italic() && !f.is_bold())
                .map(Arc::new)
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
                .map(Arc::new)
        } else {
            None
        };

        let face = if need_fallback_faces {
            injected_regular
                .or_else(|| scene_regular.cloned())
                .or_else(|| FontRegistry::discover_default_unicode_face(budget))
                .map(Arc::new)
        } else {
            None
        };
        let final_bold = if host_injected {
            bold_face
        } else if need_fallback_faces {
            bold_face.or_else(|| scene_bold.cloned().map(Arc::new))
        } else {
            None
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
            .as_deref()
            .and_then(|face| face_width_1000(face, ch))
            .unwrap_or_else(|| unicode_char_width_1000(ch))
    }

    fn resolve_bold_char_width_1000(&self, ch: char, regular_width: u16) -> u16 {
        self.bold_face
            .as_deref()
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

    #[inline]
    fn alloc_global_char_cid(&mut self, ch: char) -> u16 {
        let code = ch as u32;
        if code < 128 {
            let cached = self.ascii_global_cid[code as usize];
            if cached != 0 {
                return cached;
            }
            let next = self.next_global_cid.saturating_add(1).min(65534);
            self.next_global_cid = next;
            self.ascii_global_cid[code as usize] = next;
            self.global_cid_map.insert(CidKey::Char(ch), next);
            return next;
        }
        self.alloc_global_cid(CidKey::Char(ch))
    }

    fn alloc_global_cid(&mut self, key: CidKey) -> u16 {
        if let Some(&cid) = self.global_cid_map.get(&key) {
            return cid;
        }
        let next = self.next_global_cid.saturating_add(1).min(65534);
        self.next_global_cid = next;
        if let CidKey::Char(ch) = key {
            if (ch as u32) < 128 {
                self.ascii_global_cid[ch as usize] = next;
            }
        }
        self.global_cid_map.insert(key, next);
        next
    }

    #[inline]
    fn slot_face(&self, slot_idx: usize) -> Option<&FontFace> {
        match &self.embedded_slots[slot_idx].face_source {
            SlotFaceSource::Registry(fid) => self.registry.as_ref().and_then(|r| r.face(*fid)),
            SlotFaceSource::Owned(arc) => Some(arc.as_ref()),
        }
    }

    #[inline]
    fn resolve_face_from_source<'a>(&'a self, source: &'a SlotFaceSource) -> Option<&'a FontFace> {
        match source {
            SlotFaceSource::Registry(fid) => self.registry.as_ref().and_then(|r| r.face(*fid)),
            SlotFaceSource::Owned(arc) => Some(arc.as_ref()),
        }
    }

    /// Resolves `(face_ref, synthetic_bold, synthetic_italic)` for a requested style without cloning `FontFace`.
    fn resolve_style_face_ref(
        &self,
        family: &str,
        bold: bool,
        italic: bool,
        monospace: bool,
    ) -> Option<(&FontFace, bool, bool)> {
        if self.host_injected {
            let face_ref = match (bold, italic) {
                (true, true) => self
                    .bold_italic_face
                    .as_deref()
                    .or(self.bold_face.as_deref())
                    .or(self.italic_face.as_deref())
                    .or(self.injected_face.as_deref())?,
                (true, false) => self
                    .bold_face
                    .as_deref()
                    .or(self.injected_face.as_deref())?,
                (false, true) => self
                    .italic_face
                    .as_deref()
                    .or(self.injected_face.as_deref())?,
                (false, false) => self
                    .injected_face
                    .as_deref()
                    .or(self.bold_face.as_deref())?,
            };
            return Some((
                face_ref,
                bold && !face_ref.is_bold(),
                italic && !face_ref.is_italic(),
            ));
        }

        if let Some(ref reg) = self.registry {
            if let Some((_, face)) = reg.resolve_font_style(family, bold, italic, monospace) {
                return Some((face, bold && !face.is_bold(), italic && !face.is_italic()));
            }
        }

        if bold {
            if let Some(ref f) = self.bold_face {
                return Some((f.as_ref(), !f.is_bold(), italic && !f.is_italic()));
            }
        }
        self.injected_face
            .as_deref()
            .map(|f| (f, bold && !f.is_bold(), italic && !f.is_italic()))
    }

    /// Resolves `(SlotFaceSource, synthetic_bold, synthetic_italic)` with O(1) cost and zero `FontFace` clones.
    fn resolve_style_face_source(
        &self,
        family: &str,
        bold: bool,
        italic: bool,
        monospace: bool,
    ) -> Option<(SlotFaceSource, bool, bool)> {
        if self.host_injected {
            let face_arc = match (bold, italic) {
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
                SlotFaceSource::Owned(Arc::clone(face_arc)),
                bold && !face_arc.is_bold(),
                italic && !face_arc.is_italic(),
            ));
        }

        if let Some(ref reg) = self.registry {
            if let Some((fid, face)) = reg.resolve_font_style(family, bold, italic, monospace) {
                let syn_b = bold && !face.is_bold();
                let syn_i = italic && !face.is_italic();
                return Some((SlotFaceSource::Registry(fid), syn_b, syn_i));
            }
        }

        if bold {
            if let Some(ref f) = self.bold_face {
                return Some((
                    SlotFaceSource::Owned(Arc::clone(f)),
                    !f.is_bold(),
                    italic && !f.is_italic(),
                ));
            }
        }
        self.injected_face.as_ref().map(|f| {
            (
                SlotFaceSource::Owned(Arc::clone(f)),
                bold && !f.is_bold(),
                italic && !f.is_italic(),
            )
        })
    }

    /// Interns or fetches the embedded slot index for a resolved [`SlotFaceSource`] and style flags.
    fn ensure_slot_for_source(
        &mut self,
        face_source: SlotFaceSource,
        bold: bool,
        italic: bool,
        synthetic_bold: bool,
        synthetic_italic: bool,
    ) -> usize {
        let (face_key, ps_base_name) = {
            let Some(face) = self.resolve_face_from_source(&face_source) else {
                return 0;
            };
            let fk = if self.host_injected {
                "injected".to_string()
            } else {
                canonical_face_tag(face)
            };
            let key = EmbeddedFontKey {
                face_key: fk.clone(),
                bold,
                italic,
            };
            if let Some(&idx) = self.slot_lookup.get(&key) {
                return idx;
            }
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
            let mut ps_name = sanitize_ps_font_name(raw_ps, fallback_ps);
            if synthetic_bold && !ps_name.contains("Bold") {
                ps_name.push_str("-Bold");
            }
            if synthetic_italic && !ps_name.contains("Italic") && !ps_name.contains("Oblique") {
                ps_name.push_str("-Italic");
            }
            (fk, ps_name)
        };
        let key = EmbeddedFontKey {
            face_key,
            bold,
            italic,
        };
        let idx = self.embedded_slots.len();
        let resource_name = format!("F{}", idx + 5);
        self.embedded_slots.push(EmbeddedFontSlot {
            resource_name,
            ps_base_name,
            face_source,
            bold,
            italic,
            synthetic_bold,
            synthetic_italic,
            used_glyphs: BTreeMap::new(),
        });
        self.slot_lookup.insert(key, idx);
        idx
    }

    /// Interns or fetches the embedded slot index for a borrowed external `FontFace`, cloning it only on cache miss.
    fn ensure_slot_for_borrowed_face(
        &mut self,
        face: &FontFace,
        bold: bool,
        italic: bool,
        synthetic_bold: bool,
        synthetic_italic: bool,
    ) -> usize {
        let face_key = if self.host_injected {
            "injected".to_string()
        } else {
            canonical_face_tag(face)
        };
        let key = EmbeddedFontKey {
            face_key,
            bold,
            italic,
        };
        if let Some(&idx) = self.slot_lookup.get(&key) {
            return idx;
        }
        self.ensure_slot_for_source(
            SlotFaceSource::Owned(Arc::new(face.clone())),
            bold,
            italic,
            synthetic_bold,
            synthetic_italic,
        )
    }

    /// Interns a character into `slot_idx` and returns `(global_cid, width_1000, real_gid_in_slot_face)`.
    fn intern_char_in_slot(&mut self, slot_idx: usize, ch: char) -> (u16, u16, u16) {
        let cid = self.alloc_global_char_cid(ch);
        let primary_gid = self
            .slot_face(slot_idx)
            .map(|f| f.glyph_id(ch))
            .unwrap_or(0);

        if let Some(existing) = self.embedded_slots[slot_idx].used_glyphs.get(&cid) {
            return (cid, existing.width_1000, primary_gid);
        }

        let slot_bold = self.embedded_slots[slot_idx].bold;
        let (width_1000, fallback_face_id) = if primary_gid != 0 {
            let w = self
                .slot_face(slot_idx)
                .map(|f| face_gid_width_1000(f, primary_gid))
                .unwrap_or_else(|| default_char_width_1000(ch, slot_bold));
            (w, None)
        } else if let Some(ref reg) = self.registry {
            if let Some((fb_id, fb_gid)) = reg.resolve_char_fallback(0, ch) {
                let w = reg
                    .face(fb_id)
                    .map(|fb| face_gid_width_1000(fb, fb_gid))
                    .unwrap_or_else(|| default_char_width_1000(ch, slot_bold));
                (w, Some(fb_id))
            } else {
                (default_char_width_1000(ch, slot_bold), None)
            }
        } else {
            let sys = FontRegistry::shared_system_defaults();
            if let Some((fb_id, fb_gid)) = sys.resolve_char_fallback(0, ch) {
                let w = sys
                    .face(fb_id)
                    .map(|fb| face_gid_width_1000(fb, fb_gid))
                    .unwrap_or_else(|| default_char_width_1000(ch, slot_bold));
                (w, None)
            } else {
                (default_char_width_1000(ch, slot_bold), None)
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
        let cid = match single_char {
            Some(c) => self.alloc_global_char_cid(c),
            None => self.alloc_global_cid(CidKey::Ligature {
                unicode: cluster_text.to_string(),
                glyph_id,
            }),
        };
        if let Some(existing) = self.embedded_slots[slot_idx].used_glyphs.get(&cid) {
            return (cid, existing.width_1000);
        }

        let slot_bold = self.embedded_slots[slot_idx].bold;
        let width_1000 = if glyph_id != 0 {
            self.slot_face(slot_idx)
                .map(|face| face_gid_width_1000(face, glyph_id))
                .unwrap_or(500)
        } else if let Some(ch) = single_char {
            default_char_width_1000(ch, slot_bold)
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
        let Some((face_source, syn_b, syn_i)) =
            self.resolve_style_face_source(family, bold, italic, monospace)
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

        let slot_idx = self.ensure_slot_for_source(face_source, bold, italic, syn_b, syn_i);
        let upem = self
            .slot_face(slot_idx)
            .map(|f| f.units_per_em().max(1))
            .unwrap_or(1000) as f32;
        let kern_scale = 1000.0 / upem;
        let extra_word_1000 = if extra_word_space_pt.abs() > 1.0e-3 && font_size_pt > 0.5 {
            ((extra_word_space_pt / font_size_pt) * 1000.0).round() as i32
        } else {
            0
        };

        let mut glyph_info: Vec<(u16, u16, u16, char)> = Vec::with_capacity(text.len());
        for raw_ch in text.chars() {
            let ch = if raw_ch == '\u{2007}' || raw_ch == '\u{2009}' || (raw_ch as u32) < 0x20 {
                continue;
            } else if raw_ch == '\u{00A0}' {
                ' '
            } else {
                raw_ch
            };
            let (cid, w1000, gid) = self.intern_char_in_slot(slot_idx, ch);
            glyph_info.push((cid, w1000, gid, ch));
        }
        if glyph_info.is_empty() {
            return Vec::new();
        }

        let mut items: Vec<PdfTjItem> = Vec::with_capacity(glyph_info.len() * 2);
        let mut total_adv_1000 = 0i32;

        let face_ref = self.slot_face(slot_idx);
        let sub_opt = if self.host_injected {
            None
        } else {
            face_ref.and_then(|f| substitute_font_metrics(family, f, font_size_pt, monospace))
        };
        let fsz_q26 = Q26Pt::from_pt_f32(font_size_pt);
        for i in 0..glyph_info.len() {
            let (cid, w1000, gid, ch) = glyph_info[i];
            items.push(PdfTjItem::Cid(cid));
            total_adv_1000 += w1000 as i32;

            let mut delta_adv_1000 = 0i32;
            if let Some(sub) = sub_opt {
                if font_size_pt > 0.5 && w1000 > 0 {
                    let orig_q26 = Q26Pt::from_pt_f32((w1000 as f32) * font_size_pt * 0.001);
                    let scaled_q26 = sub.scale_char_advance_q26(ch, orig_q26, fsz_q26);
                    let scaled_1000 =
                        ((scaled_q26.to_pt_f32() / font_size_pt) * 1000.0).round() as i32;
                    delta_adv_1000 += scaled_1000 - (w1000 as i32);
                }
            }
            if ch == ' ' && extra_word_1000 != 0 {
                delta_adv_1000 += extra_word_1000;
            }
            if i + 1 < glyph_info.len() {
                let next_gid = glyph_info[i + 1].2;
                if gid != 0 && next_gid != 0 {
                    if let Some(fref) = face_ref {
                        let kern_units = fref.pair_kerning_units(gid, next_gid);
                        if kern_units != 0 {
                            let kern_1000 = ((kern_units as f32) * kern_scale).round() as i32;
                            delta_adv_1000 += kern_1000;
                        }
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

        let mut spans: Vec<StyledPdfSpan> = Vec::with_capacity(2);
        let mut cur_slot_idx: Option<usize> = None;
        let mut cur_items: Vec<PdfTjItem> = Vec::with_capacity(shaped.glyphs.len() * 2);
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

        let host_slot_idx = if self.host_injected {
            let (src, syn_b, syn_i) =
                self.resolve_style_face_source(&line.font_family, line.bold, line.italic, false)?;
            Some(self.ensure_slot_for_source(src, line.bold, line.italic, syn_b, syn_i))
        } else {
            None
        };
        let mut last_resolved_face: Option<(usize, usize)> = None;
        let mut slicer = Utf16ClusterSlicer::new(&line.text);

        for g in &shaped.glyphs {
            let rel_u16 = g.cluster_utf16.saturating_sub(line.utf16_start);
            let cluster_text = slicer.slice(rel_u16, g.cluster_utf16_len.max(1));
            if cluster_text.is_empty() {
                continue;
            }

            let slot_idx = if let Some(hs) = host_slot_idx {
                hs
            } else if let Some((prev_fid, prev_slot)) = last_resolved_face {
                if prev_fid == g.face_id {
                    prev_slot
                } else {
                    let s_idx = self.resolve_shaped_glyph_slot(g.face_id, line, page)?;
                    last_resolved_face = Some((g.face_id, s_idx));
                    s_idx
                }
            } else {
                let s_idx = self.resolve_shaped_glyph_slot(g.face_id, line, page)?;
                last_resolved_face = Some((g.face_id, s_idx));
                s_idx
            };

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
                    (Some(c), None) => self
                        .slot_face(slot_idx)
                        .map(|f| f.glyph_id(c))
                        .unwrap_or(g.glyph_id),
                    _ => g.glyph_id,
                }
            } else {
                g.glyph_id
            };

            let (cid, w1000) = self.intern_shaped_glyph_in_slot(
                slot_idx,
                effective_gid,
                cluster_text,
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

    /// Resolves the embedded slot index for a shaped glyph without cloning `FontFace`.
    fn resolve_shaped_glyph_slot(
        &mut self,
        face_id: usize,
        line: &PositionedLine,
        page: &PageScene,
    ) -> Option<usize> {
        if let Some(page_face) = page.font_registry.as_ref().and_then(|r| r.face(face_id)) {
            let syn_b = line.bold && !page_face.is_bold();
            let syn_i = line.italic && !page_face.is_italic();
            if self
                .registry
                .as_ref()
                .and_then(|sr| sr.face(face_id))
                .is_some_and(|sf| sf.fingerprint == page_face.fingerprint)
            {
                return Some(self.ensure_slot_for_source(
                    SlotFaceSource::Registry(face_id),
                    line.bold,
                    line.italic,
                    syn_b,
                    syn_i,
                ));
            }
            return Some(self.ensure_slot_for_borrowed_face(
                page_face,
                line.bold,
                line.italic,
                syn_b,
                syn_i,
            ));
        }

        let shaping_face = if line.bold {
            page.bold_shaping_face
                .as_ref()
                .or(page.shaping_face.as_ref())
        } else {
            page.shaping_face.as_ref()
        };
        if let Some(f) = shaping_face {
            let syn_b = line.bold && !f.is_bold();
            let syn_i = line.italic && !f.is_italic();
            return Some(self.ensure_slot_for_borrowed_face(
                f,
                line.bold,
                line.italic,
                syn_b,
                syn_i,
            ));
        }

        let (src, syn_b, syn_i) =
            self.resolve_style_face_source(&line.font_family, line.bold, line.italic, false)?;
        Some(self.ensure_slot_for_source(src, line.bold, line.italic, syn_b, syn_i))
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
        let Some((face, _, _)) = self.resolve_style_face_ref(family, bold, italic, monospace)
        else {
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
        let sub_opt = if self.host_injected {
            None
        } else {
            substitute_font_metrics(family, face, font_size_pt, monospace)
        };
        let fsz_q26 = Q26Pt::from_pt_f32(font_size_pt);
        let mut total_1000 = 0i32;
        let mut spaces = 0usize;
        let mut prev_gid = 0u16;
        let mut has_prev = false;

        for raw_ch in text.chars() {
            let ch = if raw_ch == '\u{2007}' || raw_ch == '\u{2009}' || (raw_ch as u32) < 0x20 {
                continue;
            } else if raw_ch == '\u{00A0}' {
                ' '
            } else {
                raw_ch
            };
            if ch == ' ' {
                spaces += 1;
            }
            let gid = face.glyph_id(ch);
            let w1000 = if gid != 0 {
                face_gid_width_1000(face, gid)
            } else if let Some(ref reg) = self.registry {
                reg.resolve_char_fallback(0, ch)
                    .and_then(|(fb_id, fb_gid)| {
                        reg.face(fb_id).map(|fb| face_gid_width_1000(fb, fb_gid))
                    })
                    .unwrap_or_else(|| default_char_width_1000(ch, bold))
            } else {
                default_char_width_1000(ch, bold)
            };
            let eff_w1000 = if let Some(sub) = sub_opt {
                if font_size_pt > 0.5 && w1000 > 0 {
                    let orig_q26 = Q26Pt::from_pt_f32((w1000 as f32) * font_size_pt * 0.001);
                    let scaled_q26 = sub.scale_char_advance_q26(ch, orig_q26, fsz_q26);
                    ((scaled_q26.to_pt_f32() / font_size_pt) * 1000.0).round() as i32
                } else {
                    w1000 as i32
                }
            } else {
                w1000 as i32
            };
            total_1000 += eff_w1000;
            if has_prev && prev_gid != 0 && gid != 0 {
                let kern = face.pair_kerning_units(prev_gid, gid);
                if kern != 0 {
                    total_1000 += ((kern as f32) * kern_scale).round() as i32;
                }
            }
            prev_gid = gid;
            has_prev = true;
        }
        (total_1000.max(0) as f32) * font_size_pt * 0.001 + (spaces as f32) * extra_word_space_pt
    }

    /// Resolves font-metric underline center offset below baseline and thickness in points using
    /// `substitute_font_metrics` and the TrueType `post` table.
    pub(crate) fn resolve_underline_metrics_pt(
        &self,
        family: &str,
        font_size_pt: f32,
        bold: bool,
        italic: bool,
        monospace: bool,
    ) -> (f32, f32) {
        let fsz = font_size_pt.max(1.0);
        if let Some((face, _, _)) = self.resolve_style_face_ref(family, bold, italic, monospace) {
            if !self.host_injected {
                if let Some(sub) = substitute_font_metrics(family, face, fsz, monospace) {
                    let (pos_ratio, thk_ratio) = sub.underline_ratios();
                    let thk = (fsz * thk_ratio).max(0.45);
                    let center_off = (fsz * pos_ratio).max(0.8);
                    return (center_off, thk);
                }
            }
            if let Some(post) = &face.post {
                let upem_u16 = face.units_per_em().max(1);
                let upem = upem_u16 as f32;
                let pos_ratio = (-(post.underline_position as f32) / upem).clamp(0.085, 0.16);
                let thk_ratio =
                    ((post.underline_thickness.max(1) as f32) / upem).clamp(0.048, 0.12);
                let thk = (fsz * thk_ratio).max(0.45);
                let half_thk = if upem_u16 > 1000 { 0.5 * thk } else { 0.0 };
                let center_off = (fsz * pos_ratio + half_thk).max(0.8);
                return (center_off, thk);
            }
        }
        ((fsz * 0.114).max(0.8), (fsz * 0.052).max(0.45))
    }

    /// Resolves font-metric strikethrough center offset above baseline and thickness in points using
    /// the OpenType `OS/2` table.
    pub(crate) fn resolve_strikeout_metrics_pt(
        &self,
        family: &str,
        font_size_pt: f32,
        bold: bool,
        italic: bool,
        monospace: bool,
    ) -> (f32, f32) {
        let fsz = font_size_pt.max(1.0);
        if let Some((face, _, _)) = self.resolve_style_face_ref(family, bold, italic, monospace) {
            let has_sub = !self.host_injected
                && substitute_font_metrics(family, face, fsz, monospace).is_some();
            if !has_sub {
                if let Some(os2) = &face.os2 {
                    let upem = (face.units_per_em().max(1)) as f32;
                    let pos_ratio = ((os2.strikeout_position as f32) / upem).clamp(0.18, 0.42);
                    let thk_ratio = ((os2.strikeout_size.max(1) as f32) / upem).clamp(0.035, 0.12);
                    let thk = (fsz * thk_ratio).max(0.45);
                    let center_off = fsz * pos_ratio;
                    return (center_off, thk);
                }
            }
        }
        (fsz * 0.255, (fsz * 0.050).max(0.45))
    }

    /// Resolves a `COLR/CPAL` vector color glyph face and glyph ID for `ch` if present in the
    /// scene registry or injected font faces.
    pub(crate) fn resolve_colr_face_for_char(
        &self,
        family: &str,
        bold: bool,
        italic: bool,
        monospace: bool,
        ch: char,
    ) -> Option<(&FontFace, u16)> {
        if let Some((face, _, _)) = self.resolve_style_face_ref(family, bold, italic, monospace) {
            if face.colr.is_some() && face.cpal.is_some() {
                let gid = face.glyph_id(ch);
                if gid != 0
                    && face
                        .colr
                        .as_ref()
                        .is_some_and(|c| c.layers_for_glyph(gid).is_some())
                {
                    return Some((face, gid));
                }
            }
        }
        if let Some(ref reg) = self.registry {
            for i in 0..reg.face_count() {
                if let Some(f) = reg.face(i) {
                    if f.colr.is_some() && f.cpal.is_some() {
                        let gid = f.glyph_id(ch);
                        if gid != 0
                            && f.colr
                                .as_ref()
                                .is_some_and(|c| c.layers_for_glyph(gid).is_some())
                        {
                            return Some((f, gid));
                        }
                    }
                }
            }
        }
        None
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
            if ch == '\u{2007}' || ch == '\u{2009}' {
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
        let mut buf = String::with_capacity(512 + self.cid_to_char.len() * 24);
        buf.push_str("/CIDInit /ProcSet findresource begin\n");
        buf.push_str("12 dict begin\n");
        buf.push_str("begincmap\n");
        buf.push_str("/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n");
        buf.push_str("/CMapName /Adobe-Identity-UCS def\n");
        buf.push_str("/CMapType 2 def\n");
        buf.push_str("1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n");

        let mut u16_buf = [0u16; 2];
        for chunk in self.cid_to_char.chunks(100) {
            let _ = writeln!(buf, "{} beginbfchar", chunk.len());
            for &(cid, ch) in chunk {
                buf.push('<');
                push_hex_u16(&mut buf, cid);
                buf.push_str("> <");
                for &unit in ch.encode_utf16(&mut u16_buf).iter() {
                    push_hex_u16(&mut buf, unit);
                }
                buf.push_str(">\n");
            }
            buf.push_str("endbfchar\n");
        }

        buf.push_str("endcmap\n");
        buf.push_str("CMapName currentdict /CMap defineresource pop\n");
        buf.push_str("end\nend\n");
        buf.into_bytes()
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
        let owned_face =
            injected_ttf.and_then(|raw| face_from_bytes(Arc::new(raw.to_vec()), "Regular", budget));
        let discovered;
        let active_face = if let Some(ref f) = owned_face {
            Some(f)
        } else if let Some(ref f) = self.injected_face {
            Some(f.as_ref())
        } else {
            discovered = FontRegistry::discover_default_unicode_face(budget);
            discovered.as_ref()
        };
        self.build_subset_sfnt_from_face(active_face, false, budget)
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
        let discovered;
        let active_face = if let Some(ref f) = self.bold_face {
            Some(f.as_ref())
        } else if let Some(ref f) = self.injected_face {
            Some(f.as_ref())
        } else {
            discovered = FontRegistry::discover_default_unicode_face(budget);
            discovered.as_ref()
        };
        self.build_subset_sfnt_from_face(active_face, true, budget)
    }

    fn build_subset_sfnt_from_face(
        &self,
        active_face: Option<&FontFace>,
        bold: bool,
        budget: &SecurityBudget,
    ) -> (Vec<u8>, Vec<(u16, u16)>) {
        let owned_entries: Vec<(u16, SlotGlyphEntry)> = self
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
        let entry_refs: Vec<(u16, &SlotGlyphEntry)> =
            owned_entries.iter().map(|(cid, e)| (*cid, e)).collect();
        let family_name = if bold {
            SUBSET_FAMILY_BOLD
        } else {
            SUBSET_FAMILY_REGULAR
        };
        let (sfnt, widths, _) = build_sfnt_from_entries(
            &entry_refs,
            active_face,
            self.registry.as_ref(),
            family_name,
            bold,
            false,
            budget,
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
                let slot_face = self.resolve_face_from_source(&slot.face_source);
                let entries: Vec<(u16, &SlotGlyphEntry)> =
                    slot.used_glyphs.iter().map(|(&cid, e)| (cid, e)).collect();
                let cmap_pairs: Vec<(u16, &str)> = entries
                    .iter()
                    .map(|&(cid, e)| (cid, e.unicode.as_str()))
                    .collect();
                let cmap_bytes = build_tounicode_cmap_from_entries(&cmap_pairs);
                let cmap_id = doc.add_stream(Vec::new(), cmap_bytes, false, budget)?;

                let cids: Vec<u16> = entries.iter().map(|&(cid, _)| cid).collect();
                let cid_to_gid_bytes = build_cid_to_gid_map_from_cids(&cids);
                let cid_to_gid_id = doc.add_stream(Vec::new(), cid_to_gid_bytes, false, budget)?;

                let (subset_sfnt, resolved_widths, metrics) = build_sfnt_from_entries(
                    &entries,
                    slot_face,
                    self.registry.as_ref(),
                    &slot.ps_base_name,
                    slot.bold,
                    slot.italic,
                    budget,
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
                let italic_angle: i64 = if slot.italic || slot_face.is_some_and(FontFace::is_italic)
                {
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
fn build_tounicode_cmap_from_entries(entries: &[(u16, &str)]) -> Vec<u8> {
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
        for &(cid, text) in chunk {
            s.push('<');
            push_hex_u16(&mut s, cid);
            s.push_str("> <");
            for unit in text.encode_utf16() {
                push_hex_u16(&mut s, unit);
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
    entries: &[(u16, &SlotGlyphEntry)],
    active_face: Option<&FontFace>,
    registry: Option<&FontRegistry>,
    ps_family: &str,
    bold: bool,
    italic: bool,
    budget: &SecurityBudget,
) -> (Vec<u8>, Vec<(u16, u16)>, SubsetFontMetrics) {
    let mut sys_reg_cache: Option<Arc<FontRegistry>> = None;
    let num_glyphs = (entries.len() + 1).min(65535);
    let mut glyf_buf: Vec<u8> = Vec::with_capacity(num_glyphs * 160);
    let mut loca_offsets: Vec<u32> = Vec::with_capacity(num_glyphs + 1);
    let mut hmtx_buf: Vec<u8> = Vec::with_capacity(num_glyphs * 4);
    let mut resolved_widths: Vec<(u16, u16)> = Vec::with_capacity(entries.len());
    let mut cmap_pairs: Vec<(u16, char)> = Vec::with_capacity(entries.len());
    let mut max_points: u16 = 4;
    let mut max_contours: u16 = 1;
    let mut end_pts_scratch: Vec<u16> = Vec::with_capacity(16);
    let mut all_pts_scratch: Vec<TtPoint> = Vec::with_capacity(128);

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
    let notdef_contours = [rect_contour(80, 0, 520, 720)];
    encode_simple_truetype_glyph_into(
        &notdef_contours,
        &mut end_pts_scratch,
        &mut all_pts_scratch,
        &mut glyf_buf,
    );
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
            let contours = convert_design_outline_to_tt_contours(&design, scale, budget);
            if !contours.is_empty() {
                return Some((contours, adv1000));
            }
        }
        None
    };

    for (slot_pos, &(cid, entry)) in entries.iter().enumerate() {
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
                let sys_reg =
                    sys_reg_cache.get_or_insert_with(FontRegistry::shared_system_defaults);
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
        resolved_widths.push((cid, adv_w));

        let lsb = contours
            .iter()
            .flat_map(|c| c.iter().map(|p| p.0))
            .min()
            .unwrap_or(0);
        if !contours.is_empty() {
            let pts_cnt: usize = contours.iter().map(|c| c.len()).sum();
            max_points = max_points.max(pts_cnt.min(65535) as u16);
            max_contours = max_contours.max(contours.len().min(65535) as u16);
            encode_simple_truetype_glyph_into(
                &contours,
                &mut end_pts_scratch,
                &mut all_pts_scratch,
                &mut glyf_buf,
            );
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

/// Maximum adaptive subdivision depth for CFF cubic-to-quadratic conversion (`2^6 = 64` segments).
const MAX_CFF_CUBIC_SUBDIV_DEPTH: u8 = 6;
/// Maximum allowed Euclidean approximation error in 1000-em font units for CFF cubic conversion.
const CFF_CUBIC_TO_QUAD_TOLERANCE_FU: f32 = 0.5;

/// Adaptively subdivides a cubic Bezier `(p0, c1, c2, p3)` in 1000-em font units into TrueType
/// quadratic off-curve/on-curve point pairs within `tolerance_fu` error, bounded by `max_depth`
/// and `max_total_points`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn subdivide_cubic_to_quad_points(
    p0: (f32, f32),
    c1: (f32, f32),
    c2: (f32, f32),
    p3: (f32, f32),
    tolerance_fu: f32,
    max_depth: u8,
    max_total_points: usize,
    out: &mut Vec<TtPoint>,
) {
    type CubicSubdivItem = ((f32, f32), (f32, f32), (f32, f32), (f32, f32), u8);
    let round_pt = |p: (f32, f32)| -> (i16, i16) {
        (
            p.0.round().clamp(-4000.0, 4000.0) as i16,
            p.1.round().clamp(-4000.0, 4000.0) as i16,
        )
    };
    let mid =
        |a: (f32, f32), b: (f32, f32)| -> (f32, f32) { ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5) };
    let tol = tolerance_fu.max(0.05);
    let err_thresh_sq = (tol * 18.0) * (tol * 18.0);
    let clamped_depth = max_depth.min(MAX_CFF_CUBIC_SUBDIV_DEPTH);

    let mut stack: Vec<CubicSubdivItem> = Vec::with_capacity(16);
    stack.push((p0, c1, c2, p3, 0));

    while let Some((s0, s1, s2, s3, depth)) = stack.pop() {
        let dx = s3.0 - 3.0 * s2.0 + 3.0 * s1.0 - s0.0;
        let dy = s3.1 - 3.0 * s2.1 + 3.0 * s1.1 - s0.1;
        let err_sq = dx * dx + dy * dy;

        if err_sq <= err_thresh_sq
            || depth >= clamped_depth
            || out.len().saturating_add(4) > max_total_points
        {
            let q = (
                (3.0 * (s1.0 + s2.0) - (s0.0 + s3.0)) * 0.25,
                (3.0 * (s1.1 + s2.1) - (s0.1 + s3.1)) * 0.25,
            );
            let qr = round_pt(q);
            let er = round_pt(s3);
            out.push((qr.0, qr.1, false));
            out.push((er.0, er.1, true));
        } else {
            let m01 = mid(s0, s1);
            let m12 = mid(s1, s2);
            let m23 = mid(s2, s3);
            let m012 = mid(m01, m12);
            let m123 = mid(m12, m23);
            let m0123 = mid(m012, m123);
            stack.push((m0123, m123, m23, s3, depth + 1));
            stack.push((s0, m01, m012, m0123, depth + 1));
        }
    }
}

pub(crate) fn convert_design_outline_to_tt_contours(
    outline: &DesignGlyphOutline,
    scale: f32,
    budget: &SecurityBudget,
) -> Vec<Vec<TtPoint>> {
    let sp_f32 = |pt: DesignPoint| -> (f32, f32) {
        (
            ((pt.x as f32) * scale).clamp(-4000.0, 4000.0),
            ((pt.y as f32) * scale).clamp(-4000.0, 4000.0),
        )
    };
    let sp = |pt: DesignPoint| -> (i16, i16) {
        let (fx, fy) = sp_f32(pt);
        (fx.round() as i16, fy.round() as i16)
    };
    let max_glyph_points = budget.max_raster_path_segments().clamp(64, 16_384);
    let mut contours: Vec<Vec<TtPoint>> = Vec::new();
    let mut cur: Vec<TtPoint> = Vec::new();
    let mut last_xy = (0i16, 0i16);
    let mut last_f32 = (0.0f32, 0.0f32);
    let mut total_pts = 0usize;

    for cmd in &outline.commands {
        if total_pts >= max_glyph_points {
            break;
        }
        match *cmd {
            DesignOutlineCmd::MoveTo(p) => {
                if cur.len() >= 3 {
                    total_pts = total_pts.saturating_add(cur.len());
                    contours.push(std::mem::take(&mut cur));
                } else {
                    cur.clear();
                }
                let fxy = sp_f32(p);
                let xy = (fxy.0.round() as i16, fxy.1.round() as i16);
                cur.push((xy.0, xy.1, true));
                last_xy = xy;
                last_f32 = fxy;
            }
            DesignOutlineCmd::LineTo(p) => {
                let fxy = sp_f32(p);
                let xy = (fxy.0.round() as i16, fxy.1.round() as i16);
                if xy != last_xy {
                    cur.push((xy.0, xy.1, true));
                    last_xy = xy;
                }
                last_f32 = fxy;
            }
            DesignOutlineCmd::QuadTo(c, p) => {
                let cxy = sp(c);
                let fxy = sp_f32(p);
                let pxy = (fxy.0.round() as i16, fxy.1.round() as i16);
                cur.push((cxy.0, cxy.1, false));
                cur.push((pxy.0, pxy.1, true));
                last_xy = pxy;
                last_f32 = fxy;
            }
            DesignOutlineCmd::CubicTo(c1, c2, p) => {
                let k1 = sp_f32(c1);
                let k2 = sp_f32(c2);
                let p3 = sp_f32(p);
                let remaining = max_glyph_points.saturating_sub(total_pts);
                subdivide_cubic_to_quad_points(
                    last_f32,
                    k1,
                    k2,
                    p3,
                    CFF_CUBIC_TO_QUAD_TOLERANCE_FU,
                    MAX_CFF_CUBIC_SUBDIV_DEPTH,
                    remaining,
                    &mut cur,
                );
                last_f32 = p3;
                last_xy = (p3.0.round() as i16, p3.1.round() as i16);
            }
            DesignOutlineCmd::Close => {
                if cur.len() >= 3 {
                    total_pts = total_pts.saturating_add(cur.len());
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

fn encode_simple_truetype_glyph_into(
    contours: &[Vec<TtPoint>],
    end_pts: &mut Vec<u16>,
    all_pts: &mut Vec<TtPoint>,
    out: &mut Vec<u8>,
) {
    if contours.is_empty() {
        return;
    }
    let mut x_min = i16::MAX;
    let mut y_min = i16::MAX;
    let mut x_max = i16::MIN;
    let mut y_max = i16::MIN;
    end_pts.clear();
    all_pts.clear();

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
        return;
    }

    out.reserve(12 + end_pts.len() * 2 + all_pts.len() * 5);
    out.extend_from_slice(&(end_pts.len() as i16).to_be_bytes());
    out.extend_from_slice(&x_min.to_be_bytes());
    out.extend_from_slice(&y_min.to_be_bytes());
    out.extend_from_slice(&x_max.to_be_bytes());
    out.extend_from_slice(&y_max.to_be_bytes());
    for &ep in end_pts.iter() {
        out.extend_from_slice(&ep.to_be_bytes());
    }
    out.extend_from_slice(&0u16.to_be_bytes());

    for &(_, _, on) in all_pts.iter() {
        out.push(if on { 0x01 } else { 0x00 });
    }
    let mut prev_x = 0i16;
    for &(x, _, _) in all_pts.iter() {
        let dx = x.wrapping_sub(prev_x);
        out.extend_from_slice(&dx.to_be_bytes());
        prev_x = x;
    }
    let mut prev_y = 0i16;
    for &(_, y, _) in all_pts.iter() {
        let dy = y.wrapping_sub(prev_y);
        out.extend_from_slice(&dy.to_be_bytes());
        prev_y = y;
    }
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
