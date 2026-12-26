#![forbid(unsafe_code)]

use crate::objects::{PdfDocumentBuilder, PdfError, PdfObjId, PdfValue};
use pgx2_contracts::SecurityBudget;
use pgx2_font::{
    assemble_sfnt_binary, DesignGlyphOutline, DesignOutlineCmd, DesignPoint, FontFace,
    FontRegistry, SfntTag,
};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Arc;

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

/// Resource name of the embedded regular CID font subset.
pub const CID_REGULAR_RESOURCE: &str = "F5";
/// Resource name of the embedded bold CID font subset.
pub const CID_BOLD_RESOURCE: &str = "F6";

const FONT_FILE2_REGULAR_SALT: u64 = 0x5454_4632;
const FONT_FILE2_BOLD_SALT: u64 = 0x5454_4642;
const SUBSET_FAMILY_REGULAR: &str = "PGX2SubsetGothic";
const SUBSET_FAMILY_BOLD: &str = "PGX2SubsetGothicBold";

/// Stroke width, relative to the font size, used to embolden glyphs when no bold face exists.
pub const SYNTHETIC_BOLD_STROKE_EM: f32 = 0.03;

#[derive(Debug, Clone, Default)]
pub struct PdfFontTable {
    char_to_cid: BTreeMap<char, u16>,
    cid_to_char: Vec<(u16, char)>,
    cid_widths_1000: Vec<(u16, u16)>,
    cid_bold_widths_1000: Vec<u16>,
    injected_face: Option<FontFace>,
    bold_face: Option<FontFace>,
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

fn face_width_1000(face: &FontFace, ch: char) -> Option<u16> {
    let real_gid = face.glyph_id(ch);
    if real_gid == 0 {
        return None;
    }
    let upem = (face.units_per_em().max(1)) as i64;
    let adv = (face.glyph_advance_units(real_gid).max(1)) as i64;
    Some(((adv * 1000 + upem / 2) / upem).clamp(120, 1400) as u16)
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
        if budget.validate().is_err() {
            return Self::new();
        }
        let regular_arc = regular_ttf.map(|raw| Arc::new(raw.to_vec()));
        let injected_regular = regular_arc
            .as_ref()
            .and_then(|arc| face_from_bytes(Arc::clone(arc), "Regular", budget));
        let bold_face = resolve_bold_face(
            regular_arc.as_ref(),
            bold_ttf,
            injected_regular.is_some(),
            budget,
        );
        let face = injected_regular.or_else(|| FontRegistry::discover_default_unicode_face(budget));
        Self {
            injected_face: face,
            bold_face,
            ..Self::default()
        }
    }

    #[inline]
    pub fn unique_unicode_cid_count(&self) -> usize {
        self.cid_to_char.len()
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
        let mut s = String::with_capacity(512 + self.cid_to_char.len() * 24);
        s.push_str("/CIDInit /ProcSet findresource begin\n");
        s.push_str("12 dict begin\n");
        s.push_str("begincmap\n");
        s.push_str("/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n");
        s.push_str("/CMapName /Adobe-Identity-UCS def\n");
        s.push_str("/CMapType 2 def\n");
        s.push_str("1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n");

        for chunk in self.cid_to_char.chunks(100) {
            let _ = writeln!(s, "{} beginbfchar", chunk.len());
            for &(cid, ch) in chunk {
                let mut u16_buf = [0u16; 2];
                let encoded = ch.encode_utf16(&mut u16_buf);
                let _ = write!(s, "<{:04X}> <", cid);
                for unit in encoded.iter() {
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

    pub fn build_cid_to_gid_map_bytes(&self) -> Vec<u8> {
        let max_cid = self
            .cid_to_char
            .iter()
            .map(|&(cid, _)| cid as usize)
            .max()
            .unwrap_or(0);
        let mut map_bytes = vec![0u8; (max_cid + 1) * 2];
        for (slot_idx, &(cid, _)) in self.cid_to_char.iter().enumerate() {
            let subset_gid = ((slot_idx + 1).min(65534)) as u16;
            let off = (cid as usize) * 2;
            if off + 2 <= map_bytes.len() {
                map_bytes[off..off + 2].copy_from_slice(&subset_gid.to_be_bytes());
            }
        }
        map_bytes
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
        let sys_reg = FontRegistry::shared_system_defaults();

        let num_glyphs = (self.cid_to_char.len() + 1).min(65535);
        let mut glyf_buf: Vec<u8> = Vec::with_capacity(num_glyphs * 96);
        let mut loca_offsets: Vec<u32> = Vec::with_capacity(num_glyphs + 1);
        let mut hmtx_buf: Vec<u8> = Vec::with_capacity(num_glyphs * 4);
        let mut resolved_widths: Vec<(u16, u16)> = Vec::with_capacity(self.cid_to_char.len());
        let mut max_points: u16 = 4;
        let mut max_contours: u16 = 1;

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

        for &(cid, ch) in &self.cid_to_char {
            let mut used_real = None;
            let try_extract = |face: &FontFace| -> Option<ExtractedContours> {
                let real_gid = face.glyph_id(ch);
                if real_gid == 0 {
                    return None;
                }
                let upem = (face.units_per_em().max(1)) as f32;
                let scale = 1000.0 / upem;
                let adv1000 = (((face.glyph_advance_units(real_gid) as f32) * scale).round() as i32)
                    .clamp(120, 1400) as u16;
                if let Ok(design) = face.extract_design_outline(real_gid) {
                    let contours = convert_design_outline_to_tt_contours(&design, scale);
                    if !contours.is_empty() {
                        return Some((contours, adv1000));
                    }
                }
                None
            };
            if let Some(face) = active_face {
                used_real = try_extract(face);
            }
            if used_real.is_none() {
                if let Some((fb_id, _)) = sys_reg.resolve_char_fallback(0, ch) {
                    if let Some(fb_face) = sys_reg.face(fb_id) {
                        used_real = try_extract(fb_face);
                    }
                }
            }

            let (contours, adv_w) = match used_real {
                Some(pair) => pair,
                None => {
                    let w = unicode_char_width_1000(ch);
                    (synthesize_procedural_unicode_contours(ch, w), w)
                }
            };
            resolved_widths.push((cid, adv_w));

            let lsb = contours
                .iter()
                .flat_map(|c| c.iter().map(|p| p.0))
                .min()
                .unwrap_or(40);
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

        let mut head = vec![0u8; 54];
        head[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        head[4..8].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        head[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes());
        head[16..18].copy_from_slice(&0x000Bu16.to_be_bytes());
        head[18..20].copy_from_slice(&1000u16.to_be_bytes());
        head[36..38].copy_from_slice(&(-100i16).to_be_bytes());
        head[38..40].copy_from_slice(&(-250i16).to_be_bytes());
        head[40..42].copy_from_slice(&1050i16.to_be_bytes());
        head[42..44].copy_from_slice(&950i16.to_be_bytes());
        head[44..46].copy_from_slice(&u16::from(bold).to_be_bytes());
        head[46..48].copy_from_slice(&8u16.to_be_bytes());
        head[48..50].copy_from_slice(&2i16.to_be_bytes());
        head[50..52].copy_from_slice(&1i16.to_be_bytes());

        let mut hhea = vec![0u8; 36];
        hhea[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        hhea[4..6].copy_from_slice(&840i16.to_be_bytes());
        hhea[6..8].copy_from_slice(&(-180i16).to_be_bytes());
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

        let mut os2 = vec![0u8; 78];
        os2[0..2].copy_from_slice(&1u16.to_be_bytes());
        os2[2..4].copy_from_slice(&900i16.to_be_bytes());
        os2[4..6].copy_from_slice(&(if bold { 700u16 } else { 400u16 }).to_be_bytes());
        os2[6..8].copy_from_slice(&5u16.to_be_bytes());
        os2[68..70].copy_from_slice(&840i16.to_be_bytes());
        os2[70..72].copy_from_slice(&(-180i16).to_be_bytes());
        os2[72..74].copy_from_slice(&90i16.to_be_bytes());
        os2[74..76].copy_from_slice(&880u16.to_be_bytes());
        os2[76..78].copy_from_slice(&200u16.to_be_bytes());

        let cmap = build_format12_cmap(&self.cid_to_char);
        let name = build_minimal_name_table(if bold {
            SUBSET_FAMILY_BOLD
        } else {
            SUBSET_FAMILY_REGULAR
        });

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
        (sfnt, resolved_widths)
    }

    pub fn register_pdf_font_resources(
        &self,
        doc: &mut PdfDocumentBuilder,
        embedded_ttf: Option<&[u8]>,
        budget: &SecurityBudget,
    ) -> Result<Vec<(String, PdfValue)>, PdfError> {
        budget.validate()?;
        let mut font_entries: Vec<(String, PdfValue)> = Vec::with_capacity(6);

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

        if !self.cid_to_char.is_empty() {
            let cmap_bytes = self.build_tounicode_cmap_bytes();
            let cmap_id = doc.add_stream(Vec::new(), cmap_bytes, false, budget)?;

            let regular_subset = self.build_subset_truetype_sfnt(embedded_ttf, budget);
            let bold_subset = self.build_bold_subset_truetype_sfnt(budget);

            let cid_to_gid_bytes = self.build_cid_to_gid_map_bytes();
            let cid_to_gid_id = doc.add_stream(Vec::new(), cid_to_gid_bytes, true, budget)?;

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
                let mut w_array: Vec<PdfValue> = Vec::with_capacity(resolved_widths.len() * 2);
                for &(cid, width) in &resolved_widths {
                    w_array.push(PdfValue::Int(cid as i64));
                    w_array.push(PdfValue::Array(vec![PdfValue::Int(width as i64)]));
                }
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

fn build_format12_cmap(cid_to_char: &[(u16, char)]) -> Vec<u8> {
    let mut sorted: Vec<(u32, u32)> = cid_to_char
        .iter()
        .enumerate()
        .map(|(i, &(_, ch))| (ch as u32, (i + 1) as u32))
        .collect();
    sorted.sort_unstable_by_key(|p| p.0);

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
