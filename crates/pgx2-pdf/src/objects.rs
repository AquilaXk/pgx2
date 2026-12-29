#![forbid(unsafe_code)]

use pgx2_contracts::{fnv1a64_fingerprint, BudgetViolation, SecurityBudget};
use pgx2_drawable::DrawableError;
use pgx2_image::{zlib_compress, zlib_decompress, ImageError};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt::{self, Write as _};

const HEX_UPPER: &[u8; 16] = b"0123456789ABCDEF";

struct StackFmtBuf<const N: usize> {
    buf: [u8; N],
    len: usize,
}

impl<const N: usize> StackFmtBuf<N> {
    #[inline]
    fn new() -> Self {
        Self {
            buf: [0u8; N],
            len: 0,
        }
    }

    #[inline]
    fn as_bytes(&self) -> &[u8] {
        &self.buf[..self.len]
    }
}

impl<const N: usize> fmt::Write for StackFmtBuf<N> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let bytes = s.as_bytes();
        let avail = N.saturating_sub(self.len);
        if bytes.len() > avail {
            return Err(fmt::Error);
        }
        self.buf[self.len..self.len + bytes.len()].copy_from_slice(bytes);
        self.len += bytes.len();
        Ok(())
    }
}

#[inline]
fn write_i64_ascii(v: i64, out: &mut Vec<u8>) {
    let mut tmp = [0u8; 24];
    let mut pos = tmp.len();
    let neg = v < 0;
    let mut mag = v.unsigned_abs();
    if mag == 0 {
        out.push(b'0');
        return;
    }
    while mag > 0 {
        pos -= 1;
        tmp[pos] = b'0' + (mag % 10) as u8;
        mag /= 10;
    }
    if neg {
        pos -= 1;
        tmp[pos] = b'-';
    }
    out.extend_from_slice(&tmp[pos..]);
}

#[inline]
fn write_usize_ascii(mut v: usize, out: &mut Vec<u8>) {
    let mut tmp = [0u8; 24];
    let mut pos = tmp.len();
    if v == 0 {
        out.push(b'0');
        return;
    }
    while v > 0 {
        pos -= 1;
        tmp[pos] = b'0' + (v % 10) as u8;
        v /= 10;
    }
    out.extend_from_slice(&tmp[pos..]);
}

#[inline]
fn write_pdf_name(n: &str, out: &mut Vec<u8>) {
    out.push(b'/');
    for &b in n.as_bytes() {
        if (0x21..=0x7E).contains(&b)
            && !matches!(
                b,
                b'#' | b'/' | b'%' | b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}'
            )
        {
            out.push(b);
        } else {
            out.push(b'#');
            out.push(HEX_UPPER[(b >> 4) as usize]);
            out.push(HEX_UPPER[(b & 0xF) as usize]);
        }
    }
}

#[non_exhaustive]
#[derive(Debug)]
pub enum PdfError {
    Budget(BudgetViolation),
    Image(ImageError),
    Drawable(DrawableError),
    EmptyScene,
    InvalidStructure(&'static str),
}

impl fmt::Display for PdfError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Budget(b) => write!(f, "PDF security budget violation: {}", b),
            Self::Image(e) => write!(f, "PDF image encoding error: {}", e),
            Self::Drawable(e) => write!(f, "PDF vector path error: {}", e),
            Self::EmptyScene => write!(f, "cannot export PDF from empty scene with zero pages"),
            Self::InvalidStructure(msg) => write!(f, "invalid PDF 1.7 structure: {}", msg),
        }
    }
}

impl std::error::Error for PdfError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Budget(b) => Some(b),
            Self::Image(e) => Some(e),
            Self::Drawable(e) => Some(e),
            _ => None,
        }
    }
}

impl From<BudgetViolation> for PdfError {
    fn from(v: BudgetViolation) -> Self {
        Self::Budget(v)
    }
}

impl From<ImageError> for PdfError {
    fn from(v: ImageError) -> Self {
        Self::Image(v)
    }
}

impl From<DrawableError> for PdfError {
    fn from(v: DrawableError) -> Self {
        Self::Drawable(v)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PdfObjId(pub u32);

#[derive(Debug, Clone, PartialEq)]
pub enum PdfValue {
    Null,
    Bool(bool),
    Int(i64),
    Real(f32),
    Name(String),
    LiteralStr(String),
    Utf16BeHexStr(String),
    RawHexStr(Vec<u8>),
    Array(Vec<PdfValue>),
    Dict(Vec<(String, PdfValue)>),
    Ref(PdfObjId),
}

impl PdfValue {
    pub fn name(n: impl Into<String>) -> Self {
        Self::Name(n.into())
    }

    pub fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> Self {
        Self::Array(vec![
            Self::Real(x0),
            Self::Real(y0),
            Self::Real(x1),
            Self::Real(y1),
        ])
    }

    pub fn write_into(&self, out: &mut Vec<u8>) {
        match self {
            Self::Null => out.extend_from_slice(b"null"),
            Self::Bool(b) => out.extend_from_slice(if *b { b"true" } else { b"false" }),
            Self::Int(v) => write_i64_ascii(*v, out),
            Self::Real(v) => {
                let clean = if !v.is_finite() || v.abs() < 1.0e-5 {
                    0.0
                } else {
                    *v
                };
                let mut sb = StackFmtBuf::<32>::new();
                if write!(sb, "{:.3}", clean).is_ok() {
                    let bytes = sb.as_bytes();
                    let mut end = bytes.len();
                    if bytes.contains(&b'.') {
                        while end > 0 && bytes[end - 1] == b'0' {
                            end -= 1;
                        }
                        if end > 0 && bytes[end - 1] == b'.' {
                            end -= 1;
                        }
                    }
                    let trimmed = &bytes[..end];
                    if trimmed == b"-0" || trimmed.is_empty() {
                        out.push(b'0');
                    } else {
                        out.extend_from_slice(trimmed);
                    }
                } else {
                    let mut s = String::new();
                    let _ = write!(s, "{:.3}", clean);
                    if s.contains('.') {
                        while s.ends_with('0') {
                            s.pop();
                        }
                        if s.ends_with('.') {
                            s.pop();
                        }
                    }
                    if s == "-0" || s.is_empty() {
                        out.push(b'0');
                    } else {
                        out.extend_from_slice(s.as_bytes());
                    }
                }
            }
            Self::Name(n) => write_pdf_name(n, out),
            Self::LiteralStr(s) => {
                out.push(b'(');
                for &b in s.as_bytes() {
                    match b {
                        b'(' => out.extend_from_slice(b"\\("),
                        b')' => out.extend_from_slice(b"\\)"),
                        b'\\' => out.extend_from_slice(b"\\\\"),
                        b'\n' => out.extend_from_slice(b"\\n"),
                        b'\r' => out.extend_from_slice(b"\\r"),
                        b'\t' => out.extend_from_slice(b"\\t"),
                        0x20..=0x7E => out.push(b),
                        _ => {
                            out.push(b'\\');
                            out.push(b'0' + ((b >> 6) & 7));
                            out.push(b'0' + ((b >> 3) & 7));
                            out.push(b'0' + (b & 7));
                        }
                    }
                }
                out.push(b')');
            }
            Self::Utf16BeHexStr(s) => {
                out.extend_from_slice(b"<FEFF");
                for unit in s.encode_utf16() {
                    out.push(HEX_UPPER[((unit >> 12) & 0xF) as usize]);
                    out.push(HEX_UPPER[((unit >> 8) & 0xF) as usize]);
                    out.push(HEX_UPPER[((unit >> 4) & 0xF) as usize]);
                    out.push(HEX_UPPER[(unit & 0xF) as usize]);
                }
                out.push(b'>');
            }
            Self::RawHexStr(bytes) => {
                out.push(b'<');
                for &b in bytes {
                    out.push(HEX_UPPER[(b >> 4) as usize]);
                    out.push(HEX_UPPER[(b & 0xF) as usize]);
                }
                out.push(b'>');
            }
            Self::Array(items) => {
                out.push(b'[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(b' ');
                    }
                    item.write_into(out);
                }
                out.push(b']');
            }
            Self::Dict(entries) => {
                out.extend_from_slice(b"<<");
                for (k, v) in entries {
                    out.push(b' ');
                    write_pdf_name(k, out);
                    out.push(b' ');
                    v.write_into(out);
                }
                out.extend_from_slice(b" >>");
            }
            Self::Ref(id) => {
                write_usize_ascii(id.0 as usize, out);
                out.extend_from_slice(b" 0 R");
            }
        }
    }
}

#[derive(Debug, Clone)]
pub enum PdfObjectBody {
    Value(PdfValue),
    Stream {
        dict: Vec<(String, PdfValue)>,
        payload: Vec<u8>,
        already_compressed: bool,
    },
}

#[derive(Debug, Clone)]
pub struct PdfDocumentBuilder {
    objects: Vec<Option<PdfObjectBody>>,
    compress_streams: bool,
    stream_dedup: BTreeMap<(u64, usize), PdfObjId>,
    pub dedup_hits: usize,
}

impl PdfDocumentBuilder {
    pub fn new(compress_streams: bool) -> Self {
        Self {
            objects: Vec::with_capacity(128),
            compress_streams,
            stream_dedup: BTreeMap::new(),
            dedup_hits: 0,
        }
    }

    pub fn reserve_id(&mut self, budget: &SecurityBudget) -> Result<PdfObjId, PdfError> {
        budget.validate()?;
        let next_num = (self.objects.len() as u32) + 1;
        budget.check_pdf_objects(next_num as usize)?;
        self.objects.push(None);
        Ok(PdfObjId(next_num))
    }

    pub fn set_object(&mut self, id: PdfObjId, body: PdfObjectBody) {
        let idx = (id.0.saturating_sub(1)) as usize;
        if idx < self.objects.len() {
            self.objects[idx] = Some(body);
        }
    }

    pub fn add_value(
        &mut self,
        val: PdfValue,
        budget: &SecurityBudget,
    ) -> Result<PdfObjId, PdfError> {
        budget.validate()?;
        let id = self.reserve_id(budget)?;
        self.set_object(id, PdfObjectBody::Value(val));
        Ok(id)
    }

    pub fn add_stream(
        &mut self,
        dict: Vec<(String, PdfValue)>,
        payload: Vec<u8>,
        already_compressed: bool,
        budget: &SecurityBudget,
    ) -> Result<PdfObjId, PdfError> {
        budget.validate()?;
        let id = self.reserve_id(budget)?;
        self.set_object(
            id,
            PdfObjectBody::Stream {
                dict,
                payload,
                already_compressed,
            },
        );
        Ok(id)
    }

    pub fn add_deduped_stream(
        &mut self,
        tag_salt: u64,
        dict: Vec<(String, PdfValue)>,
        payload: Vec<u8>,
        already_compressed: bool,
        budget: &SecurityBudget,
    ) -> Result<PdfObjId, PdfError> {
        budget.validate()?;
        let fp = fnv1a64_fingerprint(&payload) ^ tag_salt;
        let key = (fp, payload.len());
        if let Some(&existing) = self.stream_dedup.get(&key) {
            self.dedup_hits += 1;
            return Ok(existing);
        }
        let id = self.add_stream(dict, payload, already_compressed, budget)?;
        self.stream_dedup.insert(key, id);
        Ok(id)
    }

    #[inline]
    pub fn object_count(&self) -> usize {
        self.objects.len()
    }

    pub fn serialize_pdf17(
        &self,
        catalog_id: PdfObjId,
        info_id: Option<PdfObjId>,
    ) -> Result<Vec<u8>, PdfError> {
        let est_cap: usize = self
            .objects
            .iter()
            .map(|slot| match slot {
                Some(PdfObjectBody::Stream { payload, .. }) => payload.len() + 128,
                _ => 128,
            })
            .sum::<usize>()
            .saturating_add(512);
        let mut buf: Vec<u8> = Vec::with_capacity(est_cap);
        buf.extend_from_slice(b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n");

        let mut offsets: Vec<usize> = Vec::with_capacity(self.objects.len() + 1);
        offsets.push(0);

        for (i, slot) in self.objects.iter().enumerate() {
            let obj_num = i + 1;
            offsets.push(buf.len());
            write_usize_ascii(obj_num, &mut buf);
            buf.extend_from_slice(b" 0 obj\n");

            match slot {
                Some(PdfObjectBody::Value(val)) => {
                    val.write_into(&mut buf);
                    buf.push(b'\n');
                }
                Some(PdfObjectBody::Stream {
                    dict,
                    payload,
                    already_compressed,
                }) => {
                    let mut use_flate = false;
                    let encoded_bytes: Cow<'_, [u8]> =
                        if !*already_compressed && self.compress_streams && payload.len() >= 48 {
                            let compressed = zlib_compress(payload);
                            if compressed.len() + 24 < payload.len() {
                                use_flate = true;
                                Cow::Owned(compressed)
                            } else {
                                Cow::Borrowed(payload.as_slice())
                            }
                        } else {
                            Cow::Borrowed(payload.as_slice())
                        };
                    buf.extend_from_slice(b"<<");
                    for (k, v) in dict {
                        if k == "Length" {
                            continue;
                        }
                        buf.push(b' ');
                        write_pdf_name(k, &mut buf);
                        buf.push(b' ');
                        v.write_into(&mut buf);
                    }
                    if use_flate {
                        buf.extend_from_slice(b" /Filter /FlateDecode");
                    }
                    buf.extend_from_slice(b" /Length ");
                    write_usize_ascii(encoded_bytes.len(), &mut buf);
                    buf.extend_from_slice(b" >>\nstream\n");
                    buf.extend_from_slice(&encoded_bytes);
                    buf.extend_from_slice(b"\nendstream\n");
                }
                None => {
                    buf.extend_from_slice(b"null\n");
                }
            }
            buf.extend_from_slice(b"endobj\n");
        }

        let xref_offset = buf.len();
        let total_entries = self.objects.len() + 1;
        buf.extend_from_slice(b"xref\n0 ");
        write_usize_ascii(total_entries, &mut buf);
        buf.extend_from_slice(b"\n0000000000 65535 f \n");

        for &off in &offsets[1..] {
            let mut row = *b"0000000000 00000 n \n";
            let mut n = off;
            for digit in row[..10].iter_mut().rev() {
                *digit = b'0' + (n % 10) as u8;
                n /= 10;
            }
            buf.extend_from_slice(&row);
        }

        let doc_hash = fnv1a64_fingerprint(&buf);
        let mut id_bytes = Vec::with_capacity(16);
        id_bytes.extend_from_slice(&doc_hash.to_be_bytes());
        id_bytes.extend_from_slice(&(doc_hash.wrapping_mul(0x9E37_79B9_7F4A_7C15)).to_be_bytes());

        let mut trailer_dict = vec![
            ("Size".to_string(), PdfValue::Int(total_entries as i64)),
            ("Root".to_string(), PdfValue::Ref(catalog_id)),
            (
                "ID".to_string(),
                PdfValue::Array(vec![
                    PdfValue::RawHexStr(id_bytes.clone()),
                    PdfValue::RawHexStr(id_bytes),
                ]),
            ),
        ];
        if let Some(inf) = info_id {
            trailer_dict.push(("Info".to_string(), PdfValue::Ref(inf)));
        }

        buf.extend_from_slice(b"trailer\n");
        PdfValue::Dict(trailer_dict).write_into(&mut buf);
        buf.extend_from_slice(b"\nstartxref\n");
        write_usize_ascii(xref_offset, &mut buf);
        buf.extend_from_slice(b"\n%%EOF\n");
        Ok(buf)
    }
}

#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Pdf17InspectionReport {
    pub version_header: String,
    pub has_binary_marker: bool,
    pub startxref_offset: usize,
    pub xref_entry_count: usize,
    pub verified_object_offsets: usize,
    pub page_count: usize,
    pub media_boxes: Vec<[f32; 4]>,
    pub link_annotation_count: usize,
    pub outline_item_count: usize,
    pub has_tounicode_cmap: bool,
    pub extracted_unicode_text: String,
}

pub struct Pdf17Inspector;

impl Pdf17Inspector {
    pub fn inspect(
        pdf_bytes: &[u8],
        budget: &SecurityBudget,
    ) -> Result<Pdf17InspectionReport, PdfError> {
        budget.validate()?;
        if pdf_bytes.len() < 64 || !pdf_bytes.starts_with(b"%PDF-1.") {
            return Err(PdfError::InvalidStructure("missing %PDF-1.x header"));
        }
        let header_end = pdf_bytes
            .iter()
            .position(|&b| b == b'\n')
            .ok_or(PdfError::InvalidStructure("truncated PDF header"))?;
        let version_header = String::from_utf8_lossy(&pdf_bytes[..header_end])
            .trim()
            .to_string();

        let has_binary_marker = pdf_bytes
            .get(header_end + 1..header_end + 6)
            .map(|s| s.starts_with(b"%") && s[1..].iter().filter(|&&b| b >= 0x80).count() >= 4)
            .unwrap_or(false);

        if !pdf_bytes.ends_with(b"%%EOF\n") && !pdf_bytes.ends_with(b"%%EOF") {
            return Err(PdfError::InvalidStructure("missing %%EOF trailer marker"));
        }

        let tail_start = pdf_bytes.len().saturating_sub(128);
        let tail_str = String::from_utf8_lossy(&pdf_bytes[tail_start..]);
        let sx_pos = tail_str
            .rfind("startxref")
            .ok_or(PdfError::InvalidStructure("missing startxref keyword"))?;
        let after_sx = &tail_str[sx_pos + 9..];
        let startxref_offset = after_sx
            .split_whitespace()
            .next()
            .and_then(|tok| tok.parse::<usize>().ok())
            .ok_or(PdfError::InvalidStructure("invalid startxref byte offset"))?;

        if startxref_offset >= pdf_bytes.len()
            || !pdf_bytes[startxref_offset..].starts_with(b"xref\n")
        {
            return Err(PdfError::InvalidStructure(
                "startxref does not point to xref table",
            ));
        }

        let xref_slice = &pdf_bytes[startxref_offset + 5..];
        let sub_nl =
            xref_slice
                .iter()
                .position(|&b| b == b'\n')
                .ok_or(PdfError::InvalidStructure(
                    "malformed xref subsection header",
                ))?;
        let sub_hdr = String::from_utf8_lossy(&xref_slice[..sub_nl]);
        let mut sub_parts = sub_hdr.split_whitespace();
        let _first_id = sub_parts
            .next()
            .and_then(|s| s.parse::<usize>().ok())
            .ok_or(PdfError::InvalidStructure("invalid xref first object id"))?;
        let xref_entry_count = sub_parts
            .next()
            .and_then(|s| s.parse::<usize>().ok())
            .ok_or(PdfError::InvalidStructure("invalid xref count"))?;

        budget.check_pdf_objects(xref_entry_count)?;

        let rows_start = startxref_offset + 5 + sub_nl + 1;
        if rows_start + xref_entry_count * 20 > pdf_bytes.len() {
            return Err(PdfError::InvalidStructure("truncated xref rows"));
        }

        let mut verified_object_offsets = 0usize;
        let mut obj_slices: BTreeMap<u32, &[u8]> = BTreeMap::new();
        for idx in 1..xref_entry_count {
            let row_off = rows_start + idx * 20;
            let row = &pdf_bytes[row_off..row_off + 20];
            let off_str = std::str::from_utf8(&row[0..10])
                .map_err(|_| PdfError::InvalidStructure("non-ASCII xref offset"))?;
            let byte_off = off_str
                .parse::<usize>()
                .map_err(|_| PdfError::InvalidStructure("unparseable xref offset"))?;
            let expected_prefix = format!("{} 0 obj\n", idx);
            if byte_off >= pdf_bytes.len()
                || !pdf_bytes[byte_off..].starts_with(expected_prefix.as_bytes())
            {
                return Err(PdfError::InvalidStructure(
                    "xref offset does not match indirect object header",
                ));
            }
            verified_object_offsets += 1;
            let rest = &pdf_bytes[byte_off + expected_prefix.len()..startxref_offset];
            if let Some(end_pos) = find_subslice(rest, b"endobj") {
                obj_slices.insert(idx as u32, &rest[..end_pos]);
            }
        }

        let mut page_count = 0usize;
        let mut media_boxes = Vec::new();
        let mut link_annotation_count = 0usize;
        let mut outline_item_count = 0usize;
        let mut cid_to_unicode: BTreeMap<u16, String> = BTreeMap::new();
        let mut has_tounicode_cmap = false;
        let mut content_streams: Vec<Vec<u8>> = Vec::new();

        for (&_id, &raw_obj) in &obj_slices {
            let head_len = find_subslice(raw_obj, b"\nstream\n").unwrap_or(raw_obj.len());
            let dict_str = String::from_utf8_lossy(&raw_obj[..head_len]);

            if dict_str.contains("/Type /Page") && !dict_str.contains("/Type /Pages") {
                page_count += 1;
                if let Some(mb) = parse_media_box(&dict_str) {
                    media_boxes.push(mb);
                }
            }
            if dict_str.contains("/Subtype /Link") {
                link_annotation_count += 1;
            }
            if dict_str.contains("/Parent ")
                && dict_str.contains("/Dest ")
                && !dict_str.contains("/Type /Page")
            {
                outline_item_count += 1;
            }

            if let Some(stream_bytes) = decode_object_stream(raw_obj, &dict_str) {
                if stream_bytes
                    .windows(12)
                    .any(|w| w == b"beginbfchar\n" || w == b"beginbfchar ")
                {
                    has_tounicode_cmap = true;
                    parse_tounicode_bfchars(&stream_bytes, &mut cid_to_unicode);
                } else if !dict_str.contains("/Length1 ")
                    && !dict_str.contains("/Subtype /Image")
                    && stream_bytes.windows(2).any(|w| w == b"BT")
                {
                    content_streams.push(stream_bytes);
                }
            }
        }

        let mut extracted = String::new();
        for cs in &content_streams {
            extract_text_from_content_stream(cs, &cid_to_unicode, &mut extracted);
        }

        Ok(Pdf17InspectionReport {
            version_header,
            has_binary_marker,
            startxref_offset,
            xref_entry_count,
            verified_object_offsets,
            page_count,
            media_boxes,
            link_annotation_count,
            outline_item_count,
            has_tounicode_cmap,
            extracted_unicode_text: extracted,
        })
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn parse_media_box(dict_str: &str) -> Option<[f32; 4]> {
    let pos = dict_str.find("/MediaBox")?;
    let after = &dict_str[pos + 9..];
    let lb = after.find('[')?;
    let rb = after[lb + 1..].find(']')?;
    let nums: Vec<f32> = after[lb + 1..lb + 1 + rb]
        .split_whitespace()
        .filter_map(|s| s.parse::<f32>().ok())
        .collect();
    if nums.len() == 4 {
        Some([nums[0], nums[1], nums[2], nums[3]])
    } else {
        None
    }
}

fn decode_object_stream(raw_obj: &[u8], dict_str: &str) -> Option<Vec<u8>> {
    let s_marker = b"\nstream\n";
    let e_marker = b"\nendstream";
    let s_pos = find_subslice(raw_obj, s_marker)?;
    let data_start = s_pos + s_marker.len();
    let e_rel = find_subslice(&raw_obj[data_start..], e_marker)?;
    let raw_stream = &raw_obj[data_start..data_start + e_rel];
    if dict_str.contains("/FlateDecode") {
        zlib_decompress(raw_stream, raw_stream.len() * 2, 32 * 1024 * 1024).ok()
    } else {
        Some(raw_stream.to_vec())
    }
}

fn parse_tounicode_bfchars(cmap_bytes: &[u8], map: &mut BTreeMap<u16, String>) {
    let text = String::from_utf8_lossy(cmap_bytes);
    let mut in_block = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.ends_with("beginbfchar") {
            in_block = true;
            continue;
        }
        if trimmed == "endbfchar" {
            in_block = false;
            continue;
        }
        if in_block && trimmed.starts_with('<') {
            let parts: Vec<&str> = trimmed.split_whitespace().collect();
            if parts.len() >= 2 {
                let src_hex = parts[0].trim_matches(|c| c == '<' || c == '>');
                let dst_hex = parts[1].trim_matches(|c| c == '<' || c == '>');
                if let Ok(cid) = u16::from_str_radix(src_hex, 16) {
                    let mut u16_units = Vec::new();
                    let mut i = 0usize;
                    while i + 4 <= dst_hex.len() {
                        if let Ok(u) = u16::from_str_radix(&dst_hex[i..i + 4], 16) {
                            u16_units.push(u);
                        }
                        i += 4;
                    }
                    if !u16_units.is_empty() {
                        let s = String::from_utf16_lossy(&u16_units);
                        map.insert(cid, s);
                    }
                }
            }
        }
    }
}

fn extract_text_from_content_stream(
    stream: &[u8],
    cid_map: &BTreeMap<u16, String>,
    out: &mut String,
) {
    let mut i = 0usize;
    let mut in_bt = false;
    while i < stream.len() {
        if i + 2 <= stream.len()
            && &stream[i..i + 2] == b"BT"
            && (i == 0 || stream[i - 1].is_ascii_whitespace())
        {
            in_bt = true;
            i += 2;
            continue;
        }
        if i + 2 <= stream.len()
            && &stream[i..i + 2] == b"ET"
            && (i == 0 || stream[i - 1].is_ascii_whitespace())
        {
            in_bt = false;
            out.push(' ');
            i += 2;
            continue;
        }
        if !in_bt {
            i += 1;
            continue;
        }

        if stream[i] == b'(' {
            i += 1;
            while i < stream.len() && stream[i] != b')' {
                if stream[i] == b'\\' && i + 1 < stream.len() {
                    i += 1;
                    match stream[i] {
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        other => out.push(other as char),
                    }
                } else {
                    out.push(stream[i] as char);
                }
                i += 1;
            }
            i += 1;
            continue;
        }

        if stream[i] == b'<' && (i + 1 >= stream.len() || stream[i + 1] != b'<') {
            i += 1;
            let start = i;
            while i < stream.len() && stream[i] != b'>' {
                i += 1;
            }
            if let Ok(hex_str) = std::str::from_utf8(&stream[start..i]) {
                let clean: String = hex_str.chars().filter(|c| c.is_ascii_hexdigit()).collect();
                let mut k = 0usize;
                while k + 4 <= clean.len() {
                    if let Ok(cid) = u16::from_str_radix(&clean[k..k + 4], 16) {
                        if let Some(ch_s) = cid_map.get(&cid) {
                            out.push_str(ch_s);
                        }
                    }
                    k += 4;
                }
            }
            i += 1;
            continue;
        }
        i += 1;
    }
}
