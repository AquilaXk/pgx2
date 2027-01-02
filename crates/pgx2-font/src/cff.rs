#![forbid(unsafe_code)]

use crate::outline::{DesignGlyphOutline, DesignOutlineCmd, DesignPoint};
use crate::sfnt::{be_u16_at, FontError, SfntTag};

const MAX_SUBR_DEPTH: usize = 16;
const MAX_CHARSTRING_OPS: usize = 16_384;

#[derive(Debug, Clone, Copy)]
pub struct CffIndex<'a> {
    data: &'a [u8],
    count: usize,
    off_size: usize,
    offsets_base: usize,
    data_base: usize,
    end_offset: usize,
}

impl<'a> CffIndex<'a> {
    pub fn parse(cff: &'a [u8], start: usize) -> Result<Self, FontError> {
        let count = be_u16_at(cff, start).ok_or(FontError::CorruptTable {
            tag: SfntTag::CFF,
            detail: "CFF INDEX count truncated",
        })? as usize;
        if count == 0 {
            return Ok(Self {
                data: cff,
                count: 0,
                off_size: 1,
                offsets_base: start + 2,
                data_base: start + 2,
                end_offset: start + 2,
            });
        }
        let off_size = *cff.get(start + 2).ok_or(FontError::CorruptTable {
            tag: SfntTag::CFF,
            detail: "CFF INDEX offSize truncated",
        })? as usize;
        if !(1..=4).contains(&off_size) {
            return Err(FontError::CorruptTable {
                tag: SfntTag::CFF,
                detail: "CFF INDEX offSize outside 1..=4",
            });
        }
        let offsets_base = start + 3;
        let offsets_len = (count + 1)
            .checked_mul(off_size)
            .ok_or(FontError::CorruptTable {
                tag: SfntTag::CFF,
                detail: "CFF INDEX offset table overflow",
            })?;
        let data_base_plus_1 =
            offsets_base
                .checked_add(offsets_len)
                .ok_or(FontError::CorruptTable {
                    tag: SfntTag::CFF,
                    detail: "CFF INDEX data_base overflow",
                })?;
        if data_base_plus_1 > cff.len() {
            return Err(FontError::CorruptTable {
                tag: SfntTag::CFF,
                detail: "CFF INDEX offset array out of bounds",
            });
        }
        let last_off = read_off(cff, offsets_base + count * off_size, off_size)?;
        if last_off == 0 {
            return Err(FontError::CorruptTable {
                tag: SfntTag::CFF,
                detail: "CFF INDEX zero final offset",
            });
        }
        let data_base = data_base_plus_1 - 1;
        let end_offset = data_base
            .checked_add(last_off)
            .ok_or(FontError::CorruptTable {
                tag: SfntTag::CFF,
                detail: "CFF INDEX end overflow",
            })?;
        if end_offset > cff.len() {
            return Err(FontError::CorruptTable {
                tag: SfntTag::CFF,
                detail: "CFF INDEX payload extends past table end",
            });
        }
        Ok(Self {
            data: cff,
            count,
            off_size,
            offsets_base,
            data_base,
            end_offset,
        })
    }

    #[inline]
    pub const fn len(&self) -> usize {
        self.count
    }

    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.count == 0
    }

    #[inline]
    pub const fn next_offset(&self) -> usize {
        self.end_offset
    }

    pub fn get(&self, index: usize) -> Option<&'a [u8]> {
        if index >= self.count {
            return None;
        }
        let o0 = read_off(
            self.data,
            self.offsets_base + index * self.off_size,
            self.off_size,
        )
        .ok()?;
        let o1 = read_off(
            self.data,
            self.offsets_base + (index + 1) * self.off_size,
            self.off_size,
        )
        .ok()?;
        if o1 < o0 || o0 == 0 {
            return None;
        }
        self.data.get(self.data_base + o0..self.data_base + o1)
    }
}

#[inline]
fn read_off(buf: &[u8], pos: usize, off_size: usize) -> Result<usize, FontError> {
    let s = buf
        .get(pos..pos + off_size)
        .ok_or(FontError::CorruptTable {
            tag: SfntTag::CFF,
            detail: "truncated CFF offset element",
        })?;
    let mut v = 0usize;
    for &b in s {
        v = (v << 8) | (b as usize);
    }
    Ok(v)
}

#[derive(Debug, Clone, Default)]
struct PrivateDictInfo {
    default_width_x_q16: i32,
    nominal_width_x_q16: i32,
    local_subrs_offset: Option<usize>,
}

#[derive(Debug, Clone)]
struct FdEntry {
    local_subrs_start: Option<usize>,
    default_width_x_q16: i32,
    nominal_width_x_q16: i32,
    font_matrix: Option<[f64; 6]>,
}

#[derive(Debug, Clone)]
enum FdSelect {
    SingleFont,
    Format0 { fds: Vec<u8> },
    Format3 { ranges: Vec<(u16, u16, u8)> },
}

impl FdSelect {
    fn fd_for_glyph(&self, gid: u16) -> usize {
        match self {
            FdSelect::SingleFont => 0,
            FdSelect::Format0 { fds } => fds.get(gid as usize).copied().unwrap_or(0) as usize,
            FdSelect::Format3 { ranges } => {
                match ranges.binary_search_by(|&(first, end_excl, _)| {
                    if gid < first {
                        std::cmp::Ordering::Greater
                    } else if gid >= end_excl {
                        std::cmp::Ordering::Less
                    } else {
                        std::cmp::Ordering::Equal
                    }
                }) {
                    Ok(idx) => ranges[idx].2 as usize,
                    Err(_) => 0,
                }
            }
        }
    }
}

const DEFAULT_CFF_FONT_MATRIX: [f64; 6] = [0.001, 0.0, 0.0, 0.001, 0.0, 0.0];

#[derive(Debug, Clone)]
pub struct CffFontMeta {
    pub font_name: String,
    pub is_cid_keyed: bool,
    pub charstrings_offset: usize,
    pub global_subrs_offset: usize,
    pub glyph_count: u16,
    top_font_matrix: Option<[f64; 6]>,
    fd_select: FdSelect,
    fd_entries: Vec<FdEntry>,
}

impl CffFontMeta {
    pub fn parse(cff: &[u8]) -> Result<Self, FontError> {
        if cff.len() < 8 {
            return Err(FontError::CorruptTable {
                tag: SfntTag::CFF,
                detail: "CFF header under 8 bytes",
            });
        }
        let major = cff[0];
        let hdr_size = cff[2] as usize;
        if major != 1 || hdr_size < 4 || hdr_size > cff.len() {
            return Err(FontError::UnsupportedTableVersion {
                tag: SfntTag::CFF,
                major: major as u16,
                minor: cff[1] as u16,
            });
        }

        let name_idx = CffIndex::parse(cff, hdr_size)?;
        let font_name = name_idx
            .get(0)
            .and_then(|s| std::str::from_utf8(s).ok())
            .unwrap_or("")
            .to_string();

        let top_dict_idx = CffIndex::parse(cff, name_idx.next_offset())?;
        let top_dict_raw = top_dict_idx.get(0).ok_or(FontError::CorruptTable {
            tag: SfntTag::CFF,
            detail: "missing Top DICT 0",
        })?;
        let string_idx = CffIndex::parse(cff, top_dict_idx.next_offset())?;
        let global_subrs_offset = string_idx.next_offset();
        let _global_subrs = CffIndex::parse(cff, global_subrs_offset)?;

        let top = parse_top_dict(top_dict_raw)?;
        let charstrings_offset = top.charstrings_offset.ok_or(FontError::CorruptTable {
            tag: SfntTag::CFF,
            detail: "Top DICT missing CharStrings offset (op 17)",
        })?;
        let cs_idx = CffIndex::parse(cff, charstrings_offset)?;
        let glyph_count = cs_idx.len().min(u16::MAX as usize) as u16;

        let (fd_select, fd_entries) = if top.is_cid {
            let fd_array_off = top.fd_array_offset.ok_or(FontError::CorruptTable {
                tag: SfntTag::CFF,
                detail: "CID CFF missing FDArray offset",
            })?;
            let fd_sel_off = top.fd_select_offset.ok_or(FontError::CorruptTable {
                tag: SfntTag::CFF,
                detail: "CID CFF missing FDSelect offset",
            })?;
            let fda = CffIndex::parse(cff, fd_array_off)?;
            let mut entries = Vec::with_capacity(fda.len().max(1));
            for i in 0..fda.len() {
                if let Some(fd_raw) = fda.get(i) {
                    entries.push(parse_font_dict_entry(cff, fd_raw)?);
                }
            }
            if entries.is_empty() {
                entries.push(FdEntry {
                    local_subrs_start: None,
                    default_width_x_q16: 0,
                    nominal_width_x_q16: 0,
                    font_matrix: None,
                });
            }
            let sel = parse_fd_select(cff, fd_sel_off, glyph_count as usize)?;
            (sel, entries)
        } else {
            let entry = build_fd_entry_from_private(cff, top.private_size_and_offset, None)?;
            (FdSelect::SingleFont, vec![entry])
        };

        Ok(Self {
            font_name,
            is_cid_keyed: top.is_cid,
            charstrings_offset,
            global_subrs_offset,
            glyph_count,
            top_font_matrix: top.font_matrix,
            fd_select,
            fd_entries,
        })
    }

    /// Returns the Top DICT `FontMatrix` (or the CFF default `[0.001, 0, 0, 0.001, 0, 0]`).
    #[doc(hidden)]
    pub fn font_matrix(&self) -> [f64; 6] {
        self.top_font_matrix.unwrap_or(DEFAULT_CFF_FONT_MATRIX)
    }

    pub fn decode_glyph_outline(
        &self,
        cff: &[u8],
        glyph_id: u16,
    ) -> Result<DesignGlyphOutline, FontError> {
        self.decode_glyph_outline_for_upem(cff, glyph_id, 1000)
    }

    /// Decodes a CFF glyph outline and scales it from CFF CharString units into `units_per_em`
    /// font design units using the effective Top DICT and CID Font DICT `FontMatrix`.
    #[doc(hidden)]
    pub fn decode_glyph_outline_for_upem(
        &self,
        cff: &[u8],
        glyph_id: u16,
        units_per_em: u16,
    ) -> Result<DesignGlyphOutline, FontError> {
        if glyph_id >= self.glyph_count {
            return Err(FontError::GlyphOutOfRange {
                glyph_id,
                num_glyphs: self.glyph_count,
            });
        }
        let cs_idx = CffIndex::parse(cff, self.charstrings_offset)?;
        let charstring = cs_idx
            .get(glyph_id as usize)
            .ok_or(FontError::CharStringFault("missing glyph CharString"))?;
        let global_subrs = CffIndex::parse(cff, self.global_subrs_offset)?;
        let fd_idx = self.fd_select.fd_for_glyph(glyph_id);
        let fd = self
            .fd_entries
            .get(fd_idx)
            .or_else(|| self.fd_entries.first())
            .ok_or(FontError::CharStringFault("missing FDEntry"))?;
        let local_subrs = match fd.local_subrs_start {
            Some(off) => Some(CffIndex::parse(cff, off)?),
            None => None,
        };

        let mut vm = Type2Vm::new(
            glyph_id,
            global_subrs,
            local_subrs,
            fd.default_width_x_q16,
            fd.nominal_width_x_q16,
        );
        vm.execute(charstring, 0)?;
        vm.finish();
        let eff_matrix = effective_font_matrix(self.top_font_matrix, fd.font_matrix);
        apply_cff_font_matrix(&mut vm.outline, eff_matrix, units_per_em);
        Ok(vm.outline)
    }
}

#[derive(Default)]
struct TopDictParsed {
    is_cid: bool,
    charstrings_offset: Option<usize>,
    private_size_and_offset: Option<(usize, usize)>,
    fd_array_offset: Option<usize>,
    fd_select_offset: Option<usize>,
    font_matrix: Option<[f64; 6]>,
}

fn effective_font_matrix(top: Option<[f64; 6]>, fd: Option<[f64; 6]>) -> [f64; 6] {
    match (top, fd) {
        (Some(m1), Some(m2)) => [
            m1[0] * m2[0] + m1[2] * m2[1],
            m1[1] * m2[0] + m1[3] * m2[1],
            m1[0] * m2[2] + m1[2] * m2[3],
            m1[1] * m2[2] + m1[3] * m2[3],
            m1[0] * m2[4] + m1[2] * m2[5] + m1[4],
            m1[1] * m2[4] + m1[3] * m2[5] + m1[5],
        ],
        (Some(m), None) | (None, Some(m)) => m,
        (None, None) => DEFAULT_CFF_FONT_MATRIX,
    }
}

fn apply_cff_font_matrix(outline: &mut DesignGlyphOutline, matrix: [f64; 6], units_per_em: u16) {
    let upem = (units_per_em.max(1)) as f64;
    let a = matrix[0] * upem;
    let b = matrix[1] * upem;
    let c = matrix[2] * upem;
    let d = matrix[3] * upem;
    let tx = matrix[4] * upem;
    let ty = matrix[5] * upem;

    if !a.is_finite()
        || !b.is_finite()
        || !c.is_finite()
        || !d.is_finite()
        || !tx.is_finite()
        || !ty.is_finite()
    {
        return;
    }
    if (a - 1.0).abs() <= 1e-6
        && (d - 1.0).abs() <= 1e-6
        && b.abs() <= 1e-6
        && c.abs() <= 1e-6
        && tx.abs() <= 1e-6
        && ty.abs() <= 1e-6
    {
        return;
    }

    let map_pt = |p: DesignPoint| -> DesignPoint {
        let x = p.x as f64;
        let y = p.y as f64;
        let nx = (a * x + c * y + tx)
            .round()
            .clamp(i32::MIN as f64, i32::MAX as f64) as i32;
        let ny = (b * x + d * y + ty)
            .round()
            .clamp(i32::MIN as f64, i32::MAX as f64) as i32;
        DesignPoint::new(nx, ny)
    };

    for cmd in &mut outline.commands {
        match cmd {
            DesignOutlineCmd::MoveTo(p) | DesignOutlineCmd::LineTo(p) => {
                *p = map_pt(*p);
            }
            DesignOutlineCmd::QuadTo(cp, p) => {
                *cp = map_pt(*cp);
                *p = map_pt(*p);
            }
            DesignOutlineCmd::CubicTo(c1, c2, p) => {
                *c1 = map_pt(*c1);
                *c2 = map_pt(*c2);
                *p = map_pt(*p);
            }
            DesignOutlineCmd::Close => {}
        }
    }
    outline.recompute_control_bounds();
}

fn parse_top_dict(raw: &[u8]) -> Result<TopDictParsed, FontError> {
    let mut out = TopDictParsed::default();
    let mut args: Vec<i64> = Vec::with_capacity(16);
    let mut args_f64: Vec<f64> = Vec::with_capacity(16);
    let mut pos = 0usize;
    while pos < raw.len() {
        let b0 = raw[pos];
        if b0 <= 21 {
            pos += 1;
            let op: u16 = if b0 == 12 {
                let b1 = *raw.get(pos).ok_or(FontError::CorruptTable {
                    tag: SfntTag::CFF,
                    detail: "truncated 2-byte Top DICT operator",
                })?;
                pos += 1;
                0x0C00 | (b1 as u16)
            } else {
                b0 as u16
            };
            match op {
                0x0C07 => {
                    if args_f64.len() >= 6 {
                        let base = args_f64.len() - 6;
                        let m = [
                            args_f64[base],
                            args_f64[base + 1],
                            args_f64[base + 2],
                            args_f64[base + 3],
                            args_f64[base + 4],
                            args_f64[base + 5],
                        ];
                        if m.iter().all(|v| v.is_finite()) {
                            out.font_matrix = Some(m);
                        }
                    }
                }
                17 => {
                    if let Some(&off) = args.last() {
                        if off >= 0 {
                            out.charstrings_offset = Some(off as usize);
                        }
                    }
                }
                18 => {
                    if args.len() >= 2 {
                        let sz = args[args.len() - 2];
                        let off = args[args.len() - 1];
                        if sz >= 0 && off >= 0 {
                            out.private_size_and_offset = Some((sz as usize, off as usize));
                        }
                    }
                }
                0x0C1E => {
                    out.is_cid = true;
                }
                0x0C24 => {
                    if let Some(&off) = args.last() {
                        if off >= 0 {
                            out.fd_array_offset = Some(off as usize);
                        }
                    }
                }
                0x0C25 => {
                    if let Some(&off) = args.last() {
                        if off >= 0 {
                            out.fd_select_offset = Some(off as usize);
                        }
                    }
                }
                _ => {}
            }
            args.clear();
            args_f64.clear();
        } else {
            let (val_q16, val_f64, next_pos) = read_dict_number(raw, pos)?;
            args.push(val_q16 >> 16);
            args_f64.push(val_f64);
            pos = next_pos;
        }
    }
    Ok(out)
}

fn parse_font_dict_entry(cff: &[u8], fd_raw: &[u8]) -> Result<FdEntry, FontError> {
    let parsed = parse_top_dict(fd_raw)?;
    build_fd_entry_from_private(cff, parsed.private_size_and_offset, parsed.font_matrix)
}

fn build_fd_entry_from_private(
    cff: &[u8],
    priv_spec: Option<(usize, usize)>,
    font_matrix: Option<[f64; 6]>,
) -> Result<FdEntry, FontError> {
    let (priv_size, priv_off) = match priv_spec {
        Some((s, o)) if s > 0 && o.checked_add(s).is_some_and(|e| e <= cff.len()) => (s, o),
        _ => {
            return Ok(FdEntry {
                local_subrs_start: None,
                default_width_x_q16: 0,
                nominal_width_x_q16: 0,
                font_matrix,
            })
        }
    };
    let pinfo = parse_private_dict(&cff[priv_off..priv_off + priv_size])?;
    let local_subrs_start = pinfo
        .local_subrs_offset
        .and_then(|rel| priv_off.checked_add(rel))
        .filter(|&abs| abs + 2 <= cff.len());
    Ok(FdEntry {
        local_subrs_start,
        default_width_x_q16: pinfo.default_width_x_q16,
        nominal_width_x_q16: pinfo.nominal_width_x_q16,
        font_matrix,
    })
}

fn parse_private_dict(raw: &[u8]) -> Result<PrivateDictInfo, FontError> {
    let mut info = PrivateDictInfo::default();
    let mut args_q16: Vec<i64> = Vec::with_capacity(16);
    let mut pos = 0usize;
    while pos < raw.len() {
        let b0 = raw[pos];
        if b0 <= 21 {
            pos += 1;
            let op: u16 = if b0 == 12 {
                let b1 = *raw.get(pos).ok_or(FontError::CorruptTable {
                    tag: SfntTag::CFF,
                    detail: "truncated 2-byte Private DICT operator",
                })?;
                pos += 1;
                0x0C00 | (b1 as u16)
            } else {
                b0 as u16
            };
            match op {
                19 => {
                    if let Some(&v) = args_q16.last() {
                        let rel = v >> 16;
                        if rel >= 0 {
                            info.local_subrs_offset = Some(rel as usize);
                        }
                    }
                }
                20 => {
                    if let Some(&v) = args_q16.last() {
                        info.default_width_x_q16 = v.clamp(i32::MIN as i64, i32::MAX as i64) as i32;
                    }
                }
                21 => {
                    if let Some(&v) = args_q16.last() {
                        info.nominal_width_x_q16 = v.clamp(i32::MIN as i64, i32::MAX as i64) as i32;
                    }
                }
                _ => {}
            }
            args_q16.clear();
        } else {
            let (v, next_pos) = read_dict_number_q16(raw, pos)?;
            args_q16.push(v);
            pos = next_pos;
        }
    }
    Ok(info)
}

fn parse_fd_select(cff: &[u8], off: usize, num_glyphs: usize) -> Result<FdSelect, FontError> {
    let fmt = *cff.get(off).ok_or(FontError::CorruptTable {
        tag: SfntTag::CFF,
        detail: "FDSelect format truncated",
    })?;
    match fmt {
        0 => {
            let end = off + 1 + num_glyphs;
            let s = cff.get(off + 1..end).ok_or(FontError::CorruptTable {
                tag: SfntTag::CFF,
                detail: "FDSelect format 0 truncated",
            })?;
            Ok(FdSelect::Format0 { fds: s.to_vec() })
        }
        3 => {
            let n_ranges = be_u16_at(cff, off + 1).ok_or(FontError::CorruptTable {
                tag: SfntTag::CFF,
                detail: "FDSelect format 3 nRanges truncated",
            })? as usize;
            let sentinel_off = off + 3 + n_ranges * 3;
            let sentinel = be_u16_at(cff, sentinel_off).ok_or(FontError::CorruptTable {
                tag: SfntTag::CFF,
                detail: "FDSelect format 3 sentinel truncated",
            })?;
            let mut ranges = Vec::with_capacity(n_ranges);
            for i in 0..n_ranges {
                let p = off + 3 + i * 3;
                let first = be_u16_at(cff, p).unwrap_or(0);
                let fd = cff[p + 2];
                let next_first = if i + 1 < n_ranges {
                    be_u16_at(cff, p + 3).unwrap_or(sentinel)
                } else {
                    sentinel
                };
                if first < next_first {
                    ranges.push((first, next_first, fd));
                }
            }
            Ok(FdSelect::Format3 { ranges })
        }
        _ => Err(FontError::CorruptTable {
            tag: SfntTag::CFF,
            detail: "unsupported FDSelect format",
        }),
    }
}

fn read_dict_number(raw: &[u8], pos: usize) -> Result<(i64, f64, usize), FontError> {
    let b0 = raw[pos];
    if (32..=246).contains(&b0) {
        let v = (b0 as i64) - 139;
        return Ok((v << 16, v as f64, pos + 1));
    }
    if (247..=250).contains(&b0) {
        let b1 = *raw.get(pos + 1).ok_or(FontError::CorruptTable {
            tag: SfntTag::CFF,
            detail: "truncated 2-byte positive CFF integer",
        })? as i64;
        let v = ((b0 as i64) - 247) * 256 + b1 + 108;
        return Ok((v << 16, v as f64, pos + 2));
    }
    if (251..=254).contains(&b0) {
        let b1 = *raw.get(pos + 1).ok_or(FontError::CorruptTable {
            tag: SfntTag::CFF,
            detail: "truncated 2-byte negative CFF integer",
        })? as i64;
        let v = -((b0 as i64) - 251) * 256 - b1 - 108;
        return Ok((v << 16, v as f64, pos + 2));
    }
    if b0 == 28 {
        let s = raw.get(pos + 1..pos + 3).ok_or(FontError::CorruptTable {
            tag: SfntTag::CFF,
            detail: "truncated 3-byte CFF integer",
        })?;
        let v = i16::from_be_bytes([s[0], s[1]]) as i64;
        return Ok((v << 16, v as f64, pos + 3));
    }
    if b0 == 29 {
        let s = raw.get(pos + 1..pos + 5).ok_or(FontError::CorruptTable {
            tag: SfntTag::CFF,
            detail: "truncated 5-byte CFF integer",
        })?;
        let v = i32::from_be_bytes([s[0], s[1], s[2], s[3]]) as i64;
        return Ok((v << 16, v as f64, pos + 5));
    }
    if b0 == 30 {
        let mut p = pos + 1;
        let mut buf = String::with_capacity(16);
        let mut done = false;
        while p < raw.len() && !done && buf.len() < 48 {
            let byte = raw[p];
            p += 1;
            for nib in [byte >> 4, byte & 0x0F] {
                match nib {
                    0..=9 => buf.push((b'0' + nib) as char),
                    0x0A => buf.push('.'),
                    0x0B => buf.push('E'),
                    0x0C => buf.push_str("E-"),
                    0x0E => buf.push('-'),
                    0x0F => {
                        done = true;
                        break;
                    }
                    _ => {}
                }
            }
        }
        let f = buf.parse::<f64>().unwrap_or(0.0);
        let q16 = (f * 65536.0).round() as i64;
        return Ok((q16, f, p));
    }
    Err(FontError::CorruptTable {
        tag: SfntTag::CFF,
        detail: "reserved byte in CFF DICT operand",
    })
}

fn read_dict_number_q16(raw: &[u8], pos: usize) -> Result<(i64, usize), FontError> {
    let (q16, _, next) = read_dict_number(raw, pos)?;
    Ok((q16, next))
}

#[inline]
const fn subr_bias(count: usize) -> i32 {
    if count < 1240 {
        107
    } else if count < 33900 {
        1131
    } else {
        32768
    }
}

struct Type2Vm<'a> {
    global_subrs: CffIndex<'a>,
    local_subrs: Option<CffIndex<'a>>,
    stack: Vec<i32>,
    transient: [i32; 32],
    x_q16: i32,
    y_q16: i32,
    has_width: bool,
    open_contour: bool,
    stem_count: usize,
    op_budget: usize,
    finished: bool,
    default_width_x_q16: i32,
    nominal_width_x_q16: i32,
    outline: DesignGlyphOutline,
}

impl<'a> Type2Vm<'a> {
    fn new(
        glyph_id: u16,
        global_subrs: CffIndex<'a>,
        local_subrs: Option<CffIndex<'a>>,
        default_width_x_q16: i32,
        nominal_width_x_q16: i32,
    ) -> Self {
        let _ = (default_width_x_q16, nominal_width_x_q16);
        Self {
            global_subrs,
            local_subrs,
            stack: Vec::with_capacity(64),
            transient: [0; 32],
            x_q16: 0,
            y_q16: 0,
            has_width: false,
            open_contour: false,
            stem_count: 0,
            op_budget: 0,
            finished: false,
            default_width_x_q16,
            nominal_width_x_q16,
            outline: DesignGlyphOutline::empty(glyph_id),
        }
    }

    #[inline]
    fn cur_pt(&self) -> DesignPoint {
        DesignPoint {
            x: (self.x_q16 + 32_768) >> 16,
            y: (self.y_q16 + 32_768) >> 16,
        }
    }

    fn close_if_open(&mut self) {
        if self.open_contour {
            self.outline.commands.push(DesignOutlineCmd::Close);
            self.open_contour = false;
        }
    }

    fn move_rel(&mut self, dx_q16: i32, dy_q16: i32) {
        self.close_if_open();
        self.x_q16 = self.x_q16.saturating_add(dx_q16);
        self.y_q16 = self.y_q16.saturating_add(dy_q16);
        self.outline.contour_count = self.outline.contour_count.saturating_add(1);
        self.outline
            .commands
            .push(DesignOutlineCmd::MoveTo(self.cur_pt()));
        self.open_contour = true;
    }

    fn line_rel(&mut self, dx_q16: i32, dy_q16: i32) {
        self.x_q16 = self.x_q16.saturating_add(dx_q16);
        self.y_q16 = self.y_q16.saturating_add(dy_q16);
        self.outline
            .commands
            .push(DesignOutlineCmd::LineTo(self.cur_pt()));
    }

    fn cubic_rel(&mut self, dx1: i32, dy1: i32, dx2: i32, dy2: i32, dx3: i32, dy3: i32) {
        let x1 = self.x_q16.saturating_add(dx1);
        let y1 = self.y_q16.saturating_add(dy1);
        let x2 = x1.saturating_add(dx2);
        let y2 = y1.saturating_add(dy2);
        let x3 = x2.saturating_add(dx3);
        let y3 = y2.saturating_add(dy3);
        self.x_q16 = x3;
        self.y_q16 = y3;
        let p1 = DesignPoint::new((x1 + 32_768) >> 16, (y1 + 32_768) >> 16);
        let p2 = DesignPoint::new((x2 + 32_768) >> 16, (y2 + 32_768) >> 16);
        let p3 = DesignPoint::new((x3 + 32_768) >> 16, (y3 + 32_768) >> 16);
        self.outline
            .commands
            .push(DesignOutlineCmd::CubicTo(p1, p2, p3));
    }

    fn consume_optional_width(&mut self, expected_mod: usize, expected_rem: usize) {
        if !self.has_width {
            if self.stack.len() % expected_mod == expected_rem {
                let _ = self.default_width_x_q16;
                let _ = self.nominal_width_x_q16;
                self.stack.remove(0);
            }
            self.has_width = true;
        }
    }

    fn finish(&mut self) {
        self.close_if_open();
        self.outline.recompute_control_bounds();
    }

    fn execute(&mut self, code: &'a [u8], depth: usize) -> Result<(), FontError> {
        if depth > MAX_SUBR_DEPTH {
            return Err(FontError::CharStringFault(
                "subroutine recursion depth exceeded",
            ));
        }
        let mut pc = 0usize;
        while pc < code.len() && !self.finished {
            self.op_budget += 1;
            if self.op_budget > MAX_CHARSTRING_OPS {
                return Err(FontError::CharStringFault("CharString op budget exceeded"));
            }
            let b0 = code[pc];
            if b0 == 28 {
                let s = code
                    .get(pc + 1..pc + 3)
                    .ok_or(FontError::CharStringFault("truncated int16 operand"))?;
                let v = i16::from_be_bytes([s[0], s[1]]) as i32;
                self.stack.push(v << 16);
                pc += 3;
                continue;
            }
            if b0 == 255 {
                let s = code
                    .get(pc + 1..pc + 5)
                    .ok_or(FontError::CharStringFault("truncated fixed16.16 operand"))?;
                let v = i32::from_be_bytes([s[0], s[1], s[2], s[3]]);
                self.stack.push(v);
                pc += 5;
                continue;
            }
            if (32..=246).contains(&b0) {
                self.stack.push(((b0 as i32) - 139) << 16);
                pc += 1;
                continue;
            }
            if (247..=250).contains(&b0) {
                let b1 = *code
                    .get(pc + 1)
                    .ok_or(FontError::CharStringFault("truncated +2B operand"))?
                    as i32;
                self.stack
                    .push((((b0 as i32) - 247) * 256 + b1 + 108) << 16);
                pc += 2;
                continue;
            }
            if (251..=254).contains(&b0) {
                let b1 = *code
                    .get(pc + 1)
                    .ok_or(FontError::CharStringFault("truncated -2B operand"))?
                    as i32;
                self.stack
                    .push(((-((b0 as i32) - 251) * 256) - b1 - 108) << 16);
                pc += 2;
                continue;
            }

            pc += 1;
            match b0 {
                1 | 3 | 18 | 23 => {
                    self.consume_optional_width(2, 1);
                    self.stem_count += self.stack.len() / 2;
                    self.stack.clear();
                }
                19 | 20 => {
                    self.consume_optional_width(2, 1);
                    self.stem_count += self.stack.len() / 2;
                    self.stack.clear();
                    let mask_bytes = self.stem_count.div_ceil(8);
                    if pc + mask_bytes > code.len() {
                        return Err(FontError::CharStringFault("truncated hintmask bits"));
                    }
                    pc += mask_bytes;
                }
                4 => {
                    if !self.has_width {
                        if self.stack.len() > 1 {
                            self.stack.remove(0);
                        }
                        self.has_width = true;
                    }
                    if let Some(&dy) = self.stack.first() {
                        self.move_rel(0, dy);
                    }
                    self.stack.clear();
                }
                21 => {
                    if !self.has_width {
                        if self.stack.len() > 2 {
                            self.stack.remove(0);
                        }
                        self.has_width = true;
                    }
                    if self.stack.len() >= 2 {
                        self.move_rel(self.stack[0], self.stack[1]);
                    }
                    self.stack.clear();
                }
                22 => {
                    if !self.has_width {
                        if self.stack.len() > 1 {
                            self.stack.remove(0);
                        }
                        self.has_width = true;
                    }
                    if let Some(&dx) = self.stack.first() {
                        self.move_rel(dx, 0);
                    }
                    self.stack.clear();
                }
                5 => {
                    let mut i = 0;
                    while i + 1 < self.stack.len() {
                        self.line_rel(self.stack[i], self.stack[i + 1]);
                        i += 2;
                    }
                    self.stack.clear();
                }
                6 => {
                    let mut horiz = true;
                    for i in 0..self.stack.len() {
                        let d = self.stack[i];
                        if horiz {
                            self.line_rel(d, 0);
                        } else {
                            self.line_rel(0, d);
                        }
                        horiz = !horiz;
                    }
                    self.stack.clear();
                }
                7 => {
                    let mut horiz = false;
                    for i in 0..self.stack.len() {
                        let d = self.stack[i];
                        if horiz {
                            self.line_rel(d, 0);
                        } else {
                            self.line_rel(0, d);
                        }
                        horiz = !horiz;
                    }
                    self.stack.clear();
                }
                8 => {
                    let mut i = 0;
                    while i + 5 < self.stack.len() {
                        self.cubic_rel(
                            self.stack[i],
                            self.stack[i + 1],
                            self.stack[i + 2],
                            self.stack[i + 3],
                            self.stack[i + 4],
                            self.stack[i + 5],
                        );
                        i += 6;
                    }
                    self.stack.clear();
                }
                24 => {
                    let mut i = 0;
                    while i + 7 < self.stack.len() {
                        self.cubic_rel(
                            self.stack[i],
                            self.stack[i + 1],
                            self.stack[i + 2],
                            self.stack[i + 3],
                            self.stack[i + 4],
                            self.stack[i + 5],
                        );
                        i += 6;
                    }
                    if i + 1 < self.stack.len() {
                        self.line_rel(self.stack[i], self.stack[i + 1]);
                    }
                    self.stack.clear();
                }
                25 => {
                    let mut i = 0;
                    while i + 7 < self.stack.len() {
                        self.line_rel(self.stack[i], self.stack[i + 1]);
                        i += 2;
                    }
                    if i + 5 < self.stack.len() {
                        self.cubic_rel(
                            self.stack[i],
                            self.stack[i + 1],
                            self.stack[i + 2],
                            self.stack[i + 3],
                            self.stack[i + 4],
                            self.stack[i + 5],
                        );
                    }
                    self.stack.clear();
                }
                26 => {
                    let mut i = 0;
                    let mut dx1 = 0;
                    if self.stack.len() % 4 == 1 {
                        dx1 = self.stack[0];
                        i = 1;
                    }
                    while i + 3 < self.stack.len() {
                        self.cubic_rel(
                            dx1,
                            self.stack[i],
                            self.stack[i + 1],
                            self.stack[i + 2],
                            0,
                            self.stack[i + 3],
                        );
                        dx1 = 0;
                        i += 4;
                    }
                    self.stack.clear();
                }
                27 => {
                    let mut i = 0;
                    let mut dy1 = 0;
                    if self.stack.len() % 4 == 1 {
                        dy1 = self.stack[0];
                        i = 1;
                    }
                    while i + 3 < self.stack.len() {
                        self.cubic_rel(
                            self.stack[i],
                            dy1,
                            self.stack[i + 1],
                            self.stack[i + 2],
                            self.stack[i + 3],
                            0,
                        );
                        dy1 = 0;
                        i += 4;
                    }
                    self.stack.clear();
                }
                30 => {
                    let mut i = 0;
                    let mut start_vertical = true;
                    while i + 3 < self.stack.len() {
                        let extra = if i + 5 == self.stack.len() {
                            self.stack[i + 4]
                        } else {
                            0
                        };
                        if start_vertical {
                            self.cubic_rel(
                                0,
                                self.stack[i],
                                self.stack[i + 1],
                                self.stack[i + 2],
                                self.stack[i + 3],
                                extra,
                            );
                        } else {
                            self.cubic_rel(
                                self.stack[i],
                                0,
                                self.stack[i + 1],
                                self.stack[i + 2],
                                extra,
                                self.stack[i + 3],
                            );
                        }
                        start_vertical = !start_vertical;
                        i += if extra != 0 || i + 5 == self.stack.len() {
                            5
                        } else {
                            4
                        };
                    }
                    self.stack.clear();
                }
                31 => {
                    let mut i = 0;
                    let mut start_vertical = false;
                    while i + 3 < self.stack.len() {
                        let extra = if i + 5 == self.stack.len() {
                            self.stack[i + 4]
                        } else {
                            0
                        };
                        if start_vertical {
                            self.cubic_rel(
                                0,
                                self.stack[i],
                                self.stack[i + 1],
                                self.stack[i + 2],
                                self.stack[i + 3],
                                extra,
                            );
                        } else {
                            self.cubic_rel(
                                self.stack[i],
                                0,
                                self.stack[i + 1],
                                self.stack[i + 2],
                                extra,
                                self.stack[i + 3],
                            );
                        }
                        start_vertical = !start_vertical;
                        i += if extra != 0 || i + 5 == self.stack.len() {
                            5
                        } else {
                            4
                        };
                    }
                    self.stack.clear();
                }
                10 => {
                    let raw_idx = (self.stack.pop().unwrap_or(0)) >> 16;
                    let local = self
                        .local_subrs
                        .ok_or(FontError::CharStringFault("callsubr without Local Subrs"))?;
                    let idx = raw_idx + subr_bias(local.len());
                    if idx < 0 {
                        return Err(FontError::CharStringFault("negative local subr index"));
                    }
                    let subr = local
                        .get(idx as usize)
                        .ok_or(FontError::CharStringFault("local subr index out of range"))?;
                    self.execute(subr, depth + 1)?;
                }
                29 => {
                    let raw_idx = (self.stack.pop().unwrap_or(0)) >> 16;
                    let idx = raw_idx + subr_bias(self.global_subrs.len());
                    if idx < 0 {
                        return Err(FontError::CharStringFault("negative global subr index"));
                    }
                    let subr = self
                        .global_subrs
                        .get(idx as usize)
                        .ok_or(FontError::CharStringFault("global subr index out of range"))?;
                    self.execute(subr, depth + 1)?;
                }
                11 => {
                    return Ok(());
                }
                14 => {
                    if !self.has_width {
                        self.has_width = true;
                    }
                    self.stack.clear();
                    self.finished = true;
                    return Ok(());
                }
                12 => {
                    let op2 = *code
                        .get(pc)
                        .ok_or(FontError::CharStringFault("truncated 2-byte operator"))?;
                    pc += 1;
                    self.exec_two_byte_op(op2);
                }
                _ => {
                    self.stack.clear();
                }
            }
        }
        Ok(())
    }

    fn exec_two_byte_op(&mut self, op2: u8) {
        match op2 {
            34 => {
                if self.stack.len() >= 7 {
                    let s = self.stack.clone();
                    self.cubic_rel(s[0], 0, s[1], s[2], s[3], 0);
                    self.cubic_rel(s[4], 0, s[5], -s[2], s[6], 0);
                }
                self.stack.clear();
            }
            35 => {
                if self.stack.len() >= 12 {
                    let s = self.stack.clone();
                    self.cubic_rel(s[0], s[1], s[2], s[3], s[4], s[5]);
                    self.cubic_rel(s[6], s[7], s[8], s[9], s[10], s[11]);
                }
                self.stack.clear();
            }
            36 => {
                if self.stack.len() >= 9 {
                    let s = self.stack.clone();
                    let dy_sum = s[1].saturating_add(s[3]).saturating_add(s[7]);
                    self.cubic_rel(s[0], s[1], s[2], s[3], s[4], 0);
                    self.cubic_rel(s[5], 0, s[6], s[7], s[8], -dy_sum);
                }
                self.stack.clear();
            }
            37 => {
                if self.stack.len() >= 11 {
                    let s = self.stack.clone();
                    let dx = s[0]
                        .saturating_add(s[2])
                        .saturating_add(s[4])
                        .saturating_add(s[6])
                        .saturating_add(s[8]);
                    let dy = s[1]
                        .saturating_add(s[3])
                        .saturating_add(s[5])
                        .saturating_add(s[7])
                        .saturating_add(s[9]);
                    let (dx6, dy6) = if dx.saturating_abs() > dy.saturating_abs() {
                        (s[10], -dy)
                    } else {
                        (-dx, s[10])
                    };
                    self.cubic_rel(s[0], s[1], s[2], s[3], s[4], s[5]);
                    self.cubic_rel(s[6], s[7], s[8], s[9], dx6, dy6);
                }
                self.stack.clear();
            }
            9 => {
                if let Some(v) = self.stack.pop() {
                    self.stack.push(v.saturating_abs());
                }
            }
            10 => {
                let b = self.stack.pop().unwrap_or(0);
                let a = self.stack.pop().unwrap_or(0);
                self.stack.push(a.saturating_add(b));
            }
            11 => {
                let b = self.stack.pop().unwrap_or(0);
                let a = self.stack.pop().unwrap_or(0);
                self.stack.push(a.saturating_sub(b));
            }
            12 => {
                let b = self.stack.pop().unwrap_or(65_536);
                let a = self.stack.pop().unwrap_or(0);
                let q = if b != 0 {
                    (((a as i64) << 16) / (b as i64)).clamp(i32::MIN as i64, i32::MAX as i64) as i32
                } else {
                    0
                };
                self.stack.push(q);
            }
            14 => {
                if let Some(v) = self.stack.pop() {
                    self.stack.push(v.saturating_neg());
                }
            }
            18 => {
                let _ = self.stack.pop();
            }
            20 => {
                let idx = (self.stack.pop().unwrap_or(0) >> 16) as usize;
                let val = self.stack.pop().unwrap_or(0);
                if idx < self.transient.len() {
                    self.transient[idx] = val;
                }
            }
            21 => {
                let idx = (self.stack.pop().unwrap_or(0) >> 16) as usize;
                self.stack
                    .push(self.transient.get(idx).copied().unwrap_or(0));
            }
            22 => {
                let v2 = self.stack.pop().unwrap_or(0);
                let v1 = self.stack.pop().unwrap_or(0);
                let s2 = self.stack.pop().unwrap_or(0);
                let s1 = self.stack.pop().unwrap_or(0);
                self.stack.push(if v1 <= v2 { s1 } else { s2 });
            }
            24 => {
                let b = self.stack.pop().unwrap_or(0) as i64;
                let a = self.stack.pop().unwrap_or(0) as i64;
                self.stack
                    .push(((a * b) >> 16).clamp(i32::MIN as i64, i32::MAX as i64) as i32);
            }
            27 => {
                if let Some(&v) = self.stack.last() {
                    self.stack.push(v);
                }
            }
            28 => {
                let n = self.stack.len();
                if n >= 2 {
                    self.stack.swap(n - 1, n - 2);
                }
            }
            29 => {
                let i = (self.stack.pop().unwrap_or(0) >> 16).max(0) as usize;
                let n = self.stack.len();
                let val = if i < n { self.stack[n - 1 - i] } else { 0 };
                self.stack.push(val);
            }
            _ => {
                self.stack.clear();
            }
        }
    }
}
