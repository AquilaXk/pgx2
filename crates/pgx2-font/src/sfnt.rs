#![forbid(unsafe_code)]

use pgx2_contracts::{BudgetViolation, SecurityBudget};
use std::fmt;

#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FontError {
    BufferTooShort {
        needed: usize,
        actual: usize,
    },
    InvalidSfntSignature([u8; 4]),
    EmptyTtcCollection,
    FaceIndexOutOfBounds {
        index: usize,
        total: usize,
    },
    CorruptTableDirectory(&'static str),
    MissingRequiredTable(SfntTag),
    CorruptTable {
        tag: SfntTag,
        detail: &'static str,
    },
    UnsupportedTableVersion {
        tag: SfntTag,
        major: u16,
        minor: u16,
    },
    GlyphOutOfRange {
        glyph_id: u16,
        num_glyphs: u16,
    },
    OutlineRecursionLimitExceeded(u8),
    CharStringFault(&'static str),
    BudgetExceeded(BudgetViolation),
    IoError(String),
}

impl From<BudgetViolation> for FontError {
    fn from(v: BudgetViolation) -> Self {
        FontError::BudgetExceeded(v)
    }
}

impl fmt::Display for FontError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FontError::BufferTooShort { needed, actual } => {
                write!(
                    f,
                    "font buffer too short: needed {} bytes, got {}",
                    needed, actual
                )
            }
            FontError::InvalidSfntSignature(sig) => {
                write!(f, "invalid SFNT signature: {:02X?}", sig)
            }
            FontError::EmptyTtcCollection => write!(f, "empty TrueType collection"),
            FontError::FaceIndexOutOfBounds { index, total } => {
                write!(
                    f,
                    "TTC face index {} out of bounds (total {})",
                    index, total
                )
            }
            FontError::CorruptTableDirectory(msg) => {
                write!(f, "corrupt SFNT table directory: {}", msg)
            }
            FontError::MissingRequiredTable(tag) => {
                write!(f, "missing required SFNT table: {}", tag)
            }
            FontError::CorruptTable { tag, detail } => {
                write!(f, "corrupt SFNT table {}: {}", tag, detail)
            }
            FontError::UnsupportedTableVersion { tag, major, minor } => {
                write!(
                    f,
                    "unsupported version {}.{} in table {}",
                    major, minor, tag
                )
            }
            FontError::GlyphOutOfRange {
                glyph_id,
                num_glyphs,
            } => {
                write!(
                    f,
                    "glyph id {} out of range (num_glyphs={})",
                    glyph_id, num_glyphs
                )
            }
            FontError::OutlineRecursionLimitExceeded(depth) => {
                write!(f, "compound glyph recursion limit {} exceeded", depth)
            }
            FontError::CharStringFault(msg) => write!(f, "CFF Type 2 CharString fault: {}", msg),
            FontError::BudgetExceeded(b) => write!(f, "security budget exceeded: {}", b),
            FontError::IoError(msg) => write!(f, "font I/O error: {}", msg),
        }
    }
}

impl std::error::Error for FontError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            FontError::BudgetExceeded(b) => Some(b),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct SfntTag(pub u32);

impl SfntTag {
    pub const HEAD: Self = Self::from_bytes(*b"head");
    pub const HHEA: Self = Self::from_bytes(*b"hhea");
    pub const HMTX: Self = Self::from_bytes(*b"hmtx");
    pub const MAXP: Self = Self::from_bytes(*b"maxp");
    pub const CMAP: Self = Self::from_bytes(*b"cmap");
    pub const NAME: Self = Self::from_bytes(*b"name");
    pub const OS2: Self = Self::from_bytes(*b"OS/2");
    pub const POST: Self = Self::from_bytes(*b"post");
    pub const LOCA: Self = Self::from_bytes(*b"loca");
    pub const GLYF: Self = Self::from_bytes(*b"glyf");
    pub const CFF: Self = Self::from_bytes(*b"CFF ");
    pub const CFF2: Self = Self::from_bytes(*b"CFF2");
    pub const GDEF: Self = Self::from_bytes(*b"GDEF");
    pub const GSUB: Self = Self::from_bytes(*b"GSUB");
    pub const GPOS: Self = Self::from_bytes(*b"GPOS");
    pub const BASE: Self = Self::from_bytes(*b"BASE");
    pub const JSTF: Self = Self::from_bytes(*b"JSTF");
    pub const KERN: Self = Self::from_bytes(*b"kern");
    pub const KERX: Self = Self::from_bytes(*b"kerx");
    pub const MORX: Self = Self::from_bytes(*b"morx");
    pub const TRAK: Self = Self::from_bytes(*b"trak");
    pub const FEAT: Self = Self::from_bytes(*b"feat");
    pub const PROP: Self = Self::from_bytes(*b"prop");
    pub const VHEA: Self = Self::from_bytes(*b"vhea");
    pub const VMTX: Self = Self::from_bytes(*b"vmtx");
    pub const VORG: Self = Self::from_bytes(*b"VORG");
    pub const FVAR: Self = Self::from_bytes(*b"fvar");
    pub const AVAR: Self = Self::from_bytes(*b"avar");
    pub const HVAR: Self = Self::from_bytes(*b"HVAR");
    pub const VVAR: Self = Self::from_bytes(*b"VVAR");
    pub const MVAR: Self = Self::from_bytes(*b"MVAR");
    pub const GVAR: Self = Self::from_bytes(*b"gvar");
    pub const STAT: Self = Self::from_bytes(*b"STAT");
    pub const COLR: Self = Self::from_bytes(*b"COLR");
    pub const CPAL: Self = Self::from_bytes(*b"CPAL");
    pub const SVG: Self = Self::from_bytes(*b"SVG ");
    pub const SBIX: Self = Self::from_bytes(*b"sbix");
    pub const CBDT: Self = Self::from_bytes(*b"CBDT");
    pub const CBLC: Self = Self::from_bytes(*b"CBLC");
    pub const EBDT: Self = Self::from_bytes(*b"EBDT");
    pub const EBLC: Self = Self::from_bytes(*b"EBLC");
    pub const CVT: Self = Self::from_bytes(*b"cvt ");
    pub const FPGM: Self = Self::from_bytes(*b"fpgm");
    pub const PREP: Self = Self::from_bytes(*b"prep");
    pub const GASP: Self = Self::from_bytes(*b"gasp");
    pub const HDMX: Self = Self::from_bytes(*b"hdmx");
    pub const LTSH: Self = Self::from_bytes(*b"LTSH");
    pub const VDMX: Self = Self::from_bytes(*b"VDMX");
    pub const DSIG: Self = Self::from_bytes(*b"DSIG");

    #[inline]
    pub const fn from_bytes(b: [u8; 4]) -> Self {
        Self(u32::from_be_bytes(b))
    }

    #[inline]
    pub const fn to_bytes(self) -> [u8; 4] {
        self.0.to_be_bytes()
    }

    pub fn from_ascii_padded(s: &str) -> Self {
        let mut b = [b' '; 4];
        for (i, &ch) in s.as_bytes().iter().take(4).enumerate() {
            b[i] = ch;
        }
        Self::from_bytes(b)
    }
}

impl fmt::Debug for SfntTag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SfntTag(\"{}\")", self)
    }
}

impl fmt::Display for SfntTag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let b = self.to_bytes();
        for &c in &b {
            if (0x20..=0x7E).contains(&c) {
                write!(f, "{}", c as char)?;
            } else {
                write!(f, "\\x{:02X}", c)?;
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FontTableBitmask64(pub u64);

impl FontTableBitmask64 {
    pub const BIT_HEAD: u32 = 0;
    pub const BIT_HHEA: u32 = 1;
    pub const BIT_HMTX: u32 = 2;
    pub const BIT_MAXP: u32 = 3;
    pub const BIT_CMAP: u32 = 4;
    pub const BIT_NAME: u32 = 5;
    pub const BIT_OS2: u32 = 6;
    pub const BIT_POST: u32 = 7;
    pub const BIT_LOCA: u32 = 8;
    pub const BIT_GLYF: u32 = 9;
    pub const BIT_CFF: u32 = 10;
    pub const BIT_CFF2: u32 = 11;
    pub const BIT_GDEF: u32 = 12;
    pub const BIT_GSUB: u32 = 13;
    pub const BIT_GPOS: u32 = 14;
    pub const BIT_BASE: u32 = 15;
    pub const BIT_JSTF: u32 = 16;
    pub const BIT_KERN: u32 = 17;
    pub const BIT_MORX: u32 = 18;
    pub const BIT_TRAK: u32 = 19;
    pub const BIT_FEAT: u32 = 20;
    pub const BIT_PROP: u32 = 21;
    pub const BIT_VHEA: u32 = 22;
    pub const BIT_VMTX: u32 = 23;
    pub const BIT_VORG: u32 = 24;
    pub const BIT_FVAR: u32 = 25;
    pub const BIT_AVAR: u32 = 26;
    pub const BIT_HVAR: u32 = 27;
    pub const BIT_VVAR: u32 = 28;
    pub const BIT_MVAR: u32 = 29;
    pub const BIT_GVAR: u32 = 30;
    pub const BIT_STAT: u32 = 31;
    pub const BIT_COLR: u32 = 32;
    pub const BIT_CPAL: u32 = 33;
    pub const BIT_SVG: u32 = 34;
    pub const BIT_SBIX: u32 = 35;
    pub const BIT_CBDT: u32 = 36;
    pub const BIT_CBLC: u32 = 37;
    pub const BIT_EBDT: u32 = 38;
    pub const BIT_EBLC: u32 = 39;
    pub const BIT_CVT: u32 = 40;
    pub const BIT_FPGM: u32 = 41;
    pub const BIT_PREP: u32 = 42;
    pub const BIT_GASP: u32 = 43;
    pub const BIT_HDMX: u32 = 44;
    pub const BIT_LTSH: u32 = 45;
    pub const BIT_VDMX: u32 = 46;
    pub const BIT_DSIG: u32 = 47;
    pub const BIT_KERX: u32 = 48;
    pub const BIT_OTHER: u32 = 63;

    pub const fn bit_for_tag(tag: SfntTag) -> u32 {
        match tag {
            SfntTag::HEAD => Self::BIT_HEAD,
            SfntTag::HHEA => Self::BIT_HHEA,
            SfntTag::HMTX => Self::BIT_HMTX,
            SfntTag::MAXP => Self::BIT_MAXP,
            SfntTag::CMAP => Self::BIT_CMAP,
            SfntTag::NAME => Self::BIT_NAME,
            SfntTag::OS2 => Self::BIT_OS2,
            SfntTag::POST => Self::BIT_POST,
            SfntTag::LOCA => Self::BIT_LOCA,
            SfntTag::GLYF => Self::BIT_GLYF,
            SfntTag::CFF => Self::BIT_CFF,
            SfntTag::CFF2 => Self::BIT_CFF2,
            SfntTag::GDEF => Self::BIT_GDEF,
            SfntTag::GSUB => Self::BIT_GSUB,
            SfntTag::GPOS => Self::BIT_GPOS,
            SfntTag::BASE => Self::BIT_BASE,
            SfntTag::JSTF => Self::BIT_JSTF,
            SfntTag::KERN => Self::BIT_KERN,
            SfntTag::MORX => Self::BIT_MORX,
            SfntTag::TRAK => Self::BIT_TRAK,
            SfntTag::FEAT => Self::BIT_FEAT,
            SfntTag::PROP => Self::BIT_PROP,
            SfntTag::VHEA => Self::BIT_VHEA,
            SfntTag::VMTX => Self::BIT_VMTX,
            SfntTag::VORG => Self::BIT_VORG,
            SfntTag::FVAR => Self::BIT_FVAR,
            SfntTag::AVAR => Self::BIT_AVAR,
            SfntTag::HVAR => Self::BIT_HVAR,
            SfntTag::VVAR => Self::BIT_VVAR,
            SfntTag::MVAR => Self::BIT_MVAR,
            SfntTag::GVAR => Self::BIT_GVAR,
            SfntTag::STAT => Self::BIT_STAT,
            SfntTag::COLR => Self::BIT_COLR,
            SfntTag::CPAL => Self::BIT_CPAL,
            SfntTag::SVG => Self::BIT_SVG,
            SfntTag::SBIX => Self::BIT_SBIX,
            SfntTag::CBDT => Self::BIT_CBDT,
            SfntTag::CBLC => Self::BIT_CBLC,
            SfntTag::EBDT => Self::BIT_EBDT,
            SfntTag::EBLC => Self::BIT_EBLC,
            SfntTag::CVT => Self::BIT_CVT,
            SfntTag::FPGM => Self::BIT_FPGM,
            SfntTag::PREP => Self::BIT_PREP,
            SfntTag::GASP => Self::BIT_GASP,
            SfntTag::HDMX => Self::BIT_HDMX,
            SfntTag::LTSH => Self::BIT_LTSH,
            SfntTag::VDMX => Self::BIT_VDMX,
            SfntTag::DSIG => Self::BIT_DSIG,
            SfntTag::KERX => Self::BIT_KERX,
            _ => Self::BIT_OTHER,
        }
    }

    #[inline]
    pub fn insert(&mut self, tag: SfntTag) {
        self.0 |= 1u64 << Self::bit_for_tag(tag);
    }

    #[inline]
    pub const fn has(self, tag: SfntTag) -> bool {
        let bit = Self::bit_for_tag(tag);
        if bit == Self::BIT_OTHER {
            return false;
        }
        (self.0 & (1u64 << bit)) != 0
    }

    #[inline]
    pub const fn has_truetype_outlines(self) -> bool {
        self.has(SfntTag::GLYF) && self.has(SfntTag::LOCA)
    }

    #[inline]
    pub const fn has_cff_outlines(self) -> bool {
        self.has(SfntTag::CFF) || self.has(SfntTag::CFF2)
    }

    #[inline]
    pub const fn has_opentype_layout(self) -> bool {
        self.has(SfntTag::GSUB) || self.has(SfntTag::GPOS)
    }

    #[inline]
    pub const fn has_aat_layout(self) -> bool {
        self.has(SfntTag::MORX) || self.has(SfntTag::KERN) || self.has(SfntTag::KERX)
    }

    #[inline]
    pub const fn has_vertical_metrics(self) -> bool {
        (self.has(SfntTag::VHEA) && self.has(SfntTag::VMTX)) || self.has(SfntTag::VORG)
    }

    #[inline]
    pub const fn is_variable_font(self) -> bool {
        self.has(SfntTag::FVAR)
    }

    #[inline]
    pub const fn is_color_font(self) -> bool {
        self.has(SfntTag::COLR)
            || self.has(SfntTag::SBIX)
            || self.has(SfntTag::SVG)
            || self.has(SfntTag::CBDT)
    }

    #[inline]
    pub const fn known_table_count(self) -> u32 {
        (self.0 & !(1u64 << Self::BIT_OTHER)).count_ones()
    }
}

#[derive(Debug, Clone, Copy)]
pub struct BinaryCursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> BinaryCursor<'a> {
    #[inline]
    pub const fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    #[inline]
    pub fn at(data: &'a [u8], offset: usize) -> Option<Self> {
        if offset <= data.len() {
            Some(Self { data, pos: offset })
        } else {
            None
        }
    }

    #[inline]
    pub const fn raw(&self) -> &'a [u8] {
        self.data
    }

    #[inline]
    pub const fn position(&self) -> usize {
        self.pos
    }

    #[inline]
    pub const fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    #[inline]
    pub fn seek(&mut self, offset: usize) -> Option<()> {
        if offset <= self.data.len() {
            self.pos = offset;
            Some(())
        } else {
            None
        }
    }

    #[inline]
    pub fn skip(&mut self, n: usize) -> Option<()> {
        let next = self.pos.checked_add(n)?;
        self.seek(next)
    }

    #[inline]
    pub fn read_bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(n)?;
        let s = self.data.get(self.pos..end)?;
        self.pos = end;
        Some(s)
    }

    #[inline]
    pub fn read_u8(&mut self) -> Option<u8> {
        let s = self.read_bytes(1)?;
        Some(s[0])
    }

    #[inline]
    pub fn read_i8(&mut self) -> Option<i8> {
        let s = self.read_bytes(1)?;
        Some(s[0] as i8)
    }

    #[inline]
    pub fn read_u16(&mut self) -> Option<u16> {
        let s = self.read_bytes(2)?;
        Some(u16::from_be_bytes([s[0], s[1]]))
    }

    #[inline]
    pub fn read_i16(&mut self) -> Option<i16> {
        let s = self.read_bytes(2)?;
        Some(i16::from_be_bytes([s[0], s[1]]))
    }

    #[inline]
    pub fn read_u24(&mut self) -> Option<u32> {
        let s = self.read_bytes(3)?;
        Some(((s[0] as u32) << 16) | ((s[1] as u32) << 8) | (s[2] as u32))
    }

    #[inline]
    pub fn read_u32(&mut self) -> Option<u32> {
        let s = self.read_bytes(4)?;
        Some(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
    }

    #[inline]
    pub fn read_i32(&mut self) -> Option<i32> {
        let s = self.read_bytes(4)?;
        Some(i32::from_be_bytes([s[0], s[1], s[2], s[3]]))
    }

    #[inline]
    pub fn read_u64(&mut self) -> Option<u64> {
        let s = self.read_bytes(8)?;
        Some(u64::from_be_bytes([
            s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
        ]))
    }

    #[inline]
    pub fn read_tag(&mut self) -> Option<SfntTag> {
        let s = self.read_bytes(4)?;
        Some(SfntTag::from_bytes([s[0], s[1], s[2], s[3]]))
    }

    #[inline]
    pub fn read_f2dot14(&mut self) -> Option<i16> {
        self.read_i16()
    }
}

#[inline]
pub fn be_u16_at(data: &[u8], off: usize) -> Option<u16> {
    let s = data.get(off..off.checked_add(2)?)?;
    Some(u16::from_be_bytes([s[0], s[1]]))
}

#[inline]
pub fn be_i16_at(data: &[u8], off: usize) -> Option<i16> {
    let s = data.get(off..off.checked_add(2)?)?;
    Some(i16::from_be_bytes([s[0], s[1]]))
}

#[inline]
pub fn be_u24_at(data: &[u8], off: usize) -> Option<u32> {
    let s = data.get(off..off.checked_add(3)?)?;
    Some(((s[0] as u32) << 16) | ((s[1] as u32) << 8) | (s[2] as u32))
}

#[inline]
pub fn be_u32_at(data: &[u8], off: usize) -> Option<u32> {
    let s = data.get(off..off.checked_add(4)?)?;
    Some(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

#[inline]
pub fn be_i32_at(data: &[u8], off: usize) -> Option<i32> {
    let s = data.get(off..off.checked_add(4)?)?;
    Some(i32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SfntFlavor {
    TrueType,
    OpenTypeCff,
    AppleTrueType,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SfntTableRecord {
    pub tag: SfntTag,
    pub checksum: u32,
    pub offset: usize,
    pub length: usize,
}

#[derive(Debug, Clone)]
pub struct SfntDirectory {
    pub flavor: SfntFlavor,
    pub sfnt_offset: usize,
    pub table_mask: FontTableBitmask64,
    pub records: Vec<SfntTableRecord>,
}

impl SfntDirectory {
    pub fn parse_at(
        data: &[u8],
        sfnt_offset: usize,
        budget: &SecurityBudget,
    ) -> Result<Self, FontError> {
        budget.validate()?;
        budget.check_total_bytes(data.len())?;
        let mut cur = BinaryCursor::at(data, sfnt_offset).ok_or(FontError::BufferTooShort {
            needed: sfnt_offset.saturating_add(12),
            actual: data.len(),
        })?;
        if cur.remaining() < 12 {
            return Err(FontError::BufferTooShort {
                needed: sfnt_offset + 12,
                actual: data.len(),
            });
        }
        let sig_bytes = cur
            .read_bytes(4)
            .ok_or(FontError::CorruptTableDirectory("missing signature"))?;
        let sig = [sig_bytes[0], sig_bytes[1], sig_bytes[2], sig_bytes[3]];
        let flavor = match &sig {
            [0x00, 0x01, 0x00, 0x00] => SfntFlavor::TrueType,
            b"OTTO" => SfntFlavor::OpenTypeCff,
            b"true" | b"typ1" => SfntFlavor::AppleTrueType,
            _ => return Err(FontError::InvalidSfntSignature(sig)),
        };

        let num_tables =
            cur.read_u16()
                .ok_or(FontError::CorruptTableDirectory("missing numTables"))? as usize;
        if num_tables == 0 || num_tables > 256 {
            return Err(FontError::CorruptTableDirectory(
                "numTables out of range 1..=256",
            ));
        }
        cur.skip(6)
            .ok_or(FontError::CorruptTableDirectory("truncated header"))?;

        let mut records = Vec::with_capacity(num_tables);
        let mut mask = FontTableBitmask64::default();
        for _ in 0..num_tables {
            let tag = cur
                .read_tag()
                .ok_or(FontError::CorruptTableDirectory("truncated table record"))?;
            let checksum = cur
                .read_u32()
                .ok_or(FontError::CorruptTableDirectory("truncated checksum"))?;
            let offset = cur
                .read_u32()
                .ok_or(FontError::CorruptTableDirectory("truncated offset"))?
                as usize;
            let length = cur
                .read_u32()
                .ok_or(FontError::CorruptTableDirectory("truncated length"))?
                as usize;
            let end = offset
                .checked_add(length)
                .ok_or(FontError::CorruptTableDirectory("table offset overflow"))?;
            if end > data.len() {
                return Err(FontError::CorruptTableDirectory(
                    "table extends past end of buffer",
                ));
            }
            mask.insert(tag);
            records.push(SfntTableRecord {
                tag,
                checksum,
                offset,
                length,
            });
        }
        records.sort_by_key(|r| r.tag);

        Ok(Self {
            flavor,
            sfnt_offset,
            table_mask: mask,
            records,
        })
    }

    #[inline]
    pub fn find_record(&self, tag: SfntTag) -> Option<SfntTableRecord> {
        let bit = FontTableBitmask64::bit_for_tag(tag);
        if bit != FontTableBitmask64::BIT_OTHER && !self.table_mask.has(tag) {
            return None;
        }
        let idx = self.records.binary_search_by_key(&tag, |r| r.tag).ok()?;
        Some(self.records[idx])
    }

    #[inline]
    pub fn table_slice<'a>(&self, data: &'a [u8], tag: SfntTag) -> Option<&'a [u8]> {
        let rec = self.find_record(tag)?;
        data.get(rec.offset..rec.offset + rec.length)
    }

    #[inline]
    pub fn require_table<'a>(&self, data: &'a [u8], tag: SfntTag) -> Result<&'a [u8], FontError> {
        self.table_slice(data, tag)
            .ok_or(FontError::MissingRequiredTable(tag))
    }

    pub fn verify_table_checksum(&self, data: &[u8], tag: SfntTag) -> Option<bool> {
        let rec = self.find_record(tag)?;
        let slice = data.get(rec.offset..rec.offset + rec.length)?;
        let computed = compute_sfnt_table_checksum(slice, tag == SfntTag::HEAD);
        Some(computed == rec.checksum)
    }
}

pub fn compute_sfnt_table_checksum(slice: &[u8], zero_head_adjustment: bool) -> u32 {
    let mut sum: u32 = 0;
    let mut i = 0usize;
    while i < slice.len() {
        let word = if zero_head_adjustment && i == 8 {
            0u32
        } else {
            let b0 = slice[i];
            let b1 = slice.get(i + 1).copied().unwrap_or(0);
            let b2 = slice.get(i + 2).copied().unwrap_or(0);
            let b3 = slice.get(i + 3).copied().unwrap_or(0);
            u32::from_be_bytes([b0, b1, b2, b3])
        };
        sum = sum.wrapping_add(word);
        i += 4;
    }
    sum
}

#[derive(Debug, Clone)]
pub struct TtcDirectory {
    pub major_version: u16,
    pub minor_version: u16,
    pub face_offsets: Vec<usize>,
}

impl TtcDirectory {
    pub fn is_ttc(data: &[u8]) -> bool {
        data.len() >= 12 && &data[0..4] == b"ttcf"
    }

    pub fn parse(data: &[u8], budget: &SecurityBudget) -> Result<Self, FontError> {
        budget.validate()?;
        budget.check_total_bytes(data.len())?;
        if data.len() < 12 {
            return Err(FontError::BufferTooShort {
                needed: 12,
                actual: data.len(),
            });
        }
        if &data[0..4] != b"ttcf" {
            return Err(FontError::InvalidSfntSignature([
                data[0], data[1], data[2], data[3],
            ]));
        }
        let major_version = be_u16_at(data, 4).unwrap_or(0);
        let minor_version = be_u16_at(data, 6).unwrap_or(0);
        let num_fonts = be_u32_at(data, 8).unwrap_or(0) as usize;
        if num_fonts == 0 {
            return Err(FontError::EmptyTtcCollection);
        }
        if num_fonts > 512 {
            return Err(FontError::CorruptTableDirectory(
                "TTC numFonts exceeds 512 safety ceiling",
            ));
        }
        let header_end = 12usize
            .checked_add(num_fonts * 4)
            .ok_or(FontError::CorruptTableDirectory("TTC header overflow"))?;
        if header_end > data.len() {
            return Err(FontError::BufferTooShort {
                needed: header_end,
                actual: data.len(),
            });
        }
        let mut face_offsets = Vec::with_capacity(num_fonts);
        for idx in 0..num_fonts {
            let off = be_u32_at(data, 12 + idx * 4).unwrap_or(0) as usize;
            if off + 12 > data.len() {
                return Err(FontError::CorruptTableDirectory(
                    "TTC face offset out of bounds",
                ));
            }
            face_offsets.push(off);
        }
        Ok(Self {
            major_version,
            minor_version,
            face_offsets,
        })
    }
}
