#![forbid(unsafe_code)]

use pgx2_container::{crc32_ieee, read_zip_entries_with_budget, ContainerError};
use pgx2_contracts::{BudgetViolation, SecurityBudget};
use pgx2_equation::EquationError;
use pgx2_image::{deflate_compress, ImageError};
use pgx2_model::ModelError;
use std::collections::BTreeMap;
use std::fmt;

/// Enumerates `InteropError` variants for `xml_pull`.
#[non_exhaustive]
#[derive(Debug)]
pub enum InteropError {
    Budget(BudgetViolation),
    Container(ContainerError),
    Model(ModelError),
    Equation(EquationError),
    Image(ImageError),
    MalformedXml(String),
    MissingArchivePart(String),
    InvalidEpubContainer(String),
}

impl fmt::Display for InteropError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Budget(b) => write!(f, "{}", b),
            Self::Container(e) => write!(f, "container error: {:?}", e),
            Self::Model(e) => write!(f, "model error: {:?}", e),
            Self::Equation(e) => write!(f, "equation error: {}", e),
            Self::Image(e) => write!(f, "image error: {:?}", e),
            Self::MalformedXml(msg) => write!(f, "malformed XML/HTML: {}", msg),
            Self::MissingArchivePart(part) => write!(f, "missing required package part: {}", part),
            Self::InvalidEpubContainer(msg) => write!(f, "invalid EPUB 3.3 OCF package: {}", msg),
        }
    }
}

impl std::error::Error for InteropError {}

impl From<BudgetViolation> for InteropError {
    fn from(b: BudgetViolation) -> Self {
        Self::Budget(b)
    }
}

impl From<ContainerError> for InteropError {
    fn from(e: ContainerError) -> Self {
        Self::Container(e)
    }
}

impl From<ModelError> for InteropError {
    fn from(e: ModelError) -> Self {
        Self::Model(e)
    }
}

impl From<EquationError> for InteropError {
    fn from(e: EquationError) -> Self {
        Self::Equation(e)
    }
}

impl From<ImageError> for InteropError {
    fn from(e: ImageError) -> Self {
        Self::Image(e)
    }
}

/// Represents `XmlNodeId` (xml node id) in `xml_pull`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct XmlNodeId(pub usize);

/// Enumerates `XmlNodeKind` variants for `xml_pull`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XmlNodeKind {
    DocumentRoot,
    Element {
        qname: String,
        prefix: String,
        local: String,
        attrs: Vec<(String, String)>,
    },
    Text(String),
}

/// Represents `XmlNode` (xml node) in `xml_pull`.
#[derive(Debug, Clone)]
pub struct XmlNode {
    pub id: XmlNodeId,
    pub parent: Option<XmlNodeId>,
    pub kind: XmlNodeKind,
    pub children: Vec<XmlNodeId>,
}

impl XmlNode {
    /// Returns whether `XmlNode` satisfies `is_element_local`.
    pub fn is_element_local(&self, target_local: &str) -> bool {
        match &self.kind {
            XmlNodeKind::Element { local, .. } => local.eq_ignore_ascii_case(target_local),
            _ => false,
        }
    }

    /// Returns whether `XmlNode` satisfies `is_element_qname`.
    pub fn is_element_qname(&self, target_qname: &str) -> bool {
        match &self.kind {
            XmlNodeKind::Element { qname, .. } => qname.eq_ignore_ascii_case(target_qname),
            _ => false,
        }
    }

    /// Executes `attr` on `XmlNode`.
    pub fn attr(&self, key: &str) -> Option<&str> {
        match &self.kind {
            XmlNodeKind::Element { attrs, .. } => {
                for (k, v) in attrs {
                    if k.eq_ignore_ascii_case(key) {
                        return Some(v.as_str());
                    }
                    let (_, k_local) = split_qname(k);
                    if k_local.eq_ignore_ascii_case(key) {
                        return Some(v.as_str());
                    }
                }
                None
            }
            _ => None,
        }
    }

    /// Executes `local_name` on `XmlNode`.
    pub fn local_name(&self) -> &str {
        match &self.kind {
            XmlNodeKind::Element { local, .. } => local.as_str(),
            _ => "",
        }
    }
}

/// Computes or performs `split_qname` in `xml_pull`.
#[inline]
pub fn split_qname(qname: &str) -> (&str, &str) {
    if let Some(colon) = qname.find(':') {
        (&qname[..colon], &qname[colon + 1..])
    } else {
        ("", qname)
    }
}

#[inline]
fn is_html_void_tag(local: &str) -> bool {
    matches!(
        local.to_ascii_lowercase().as_str(),
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

/// Computes or performs `decode_xml_entities` in `xml_pull`.
pub fn decode_xml_entities(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_string();
    }
    let mut out = String::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'&' {
            if let Some(rel_semi) = raw[i + 1..].find(';') {
                let ent = &raw[i + 1..i + 1 + rel_semi];
                let decoded = match ent {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    "nbsp" => Some('\u{00A0}'),
                    "mdash" => Some('\u{2014}'),
                    "ndash" => Some('\u{2013}'),
                    "pm" | "plusmn" => Some('\u{00B1}'),
                    "times" => Some('\u{00D7}'),
                    "divide" => Some('\u{00F7}'),
                    "le" => Some('\u{2264}'),
                    "ge" => Some('\u{2265}'),
                    "ne" => Some('\u{2260}'),
                    "infin" => Some('\u{221E}'),
                    "sum" => Some('\u{2211}'),
                    "int" => Some('\u{222B}'),
                    "radic" => Some('\u{221A}'),
                    "pi" => Some('\u{03C0}'),
                    "sigma" => Some('\u{03C3}'),
                    "alpha" => Some('\u{03B1}'),
                    "beta" => Some('\u{03B2}'),
                    _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                        u32::from_str_radix(&ent[2..], 16)
                            .ok()
                            .and_then(char::from_u32)
                    }
                    _ if ent.starts_with('#') => {
                        ent[1..].parse::<u32>().ok().and_then(char::from_u32)
                    }
                    _ => None,
                };
                if let Some(ch) = decoded {
                    out.push(ch);
                    i += rel_semi + 2;
                    continue;
                }
            }
        }
        let ch = raw[i..].chars().next().unwrap_or('\u{FFFD}');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Computes or performs `escape_xml_text` in `xml_pull`.
pub fn escape_xml_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\u{0000}'..='\u{0008}' | '\u{000B}' | '\u{000C}' | '\u{000E}'..='\u{001F}' => {}
            _ => out.push(ch),
        }
    }
    out
}

/// Computes or performs `escape_xml_attr` in `xml_pull`.
pub fn escape_xml_attr(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\u{0000}'..='\u{0008}' | '\u{000B}' | '\u{000C}' | '\u{000E}'..='\u{001F}' => {}
            _ => out.push(ch),
        }
    }
    out
}

/// Represents `XmlArena` (xml arena) in `xml_pull`.
#[derive(Debug, Clone)]
pub struct XmlArena {
    pub nodes: Vec<XmlNode>,
    pub root: XmlNodeId,
    pub max_observed_depth: usize,
}

impl XmlArena {
    /// Executes `parse_xml` on `XmlArena`.
    pub fn parse_xml(
        input: &str,
        html_mode: bool,
        budget: &SecurityBudget,
    ) -> Result<Self, InteropError> {
        let src = input.strip_prefix('\u{FEFF}').unwrap_or(input);
        let root_id = XmlNodeId(0);
        let mut nodes = Vec::with_capacity(128);
        nodes.push(XmlNode {
            id: root_id,
            parent: None,
            kind: XmlNodeKind::DocumentRoot,
            children: Vec::new(),
        });

        let mut stack: Vec<(XmlNodeId, String)> = vec![(root_id, String::new())];
        let mut max_observed_depth = 0usize;
        let bytes = src.as_bytes();
        let mut pos = 0usize;

        while pos < bytes.len() {
            if bytes[pos] != b'<' {
                let next_lt = src[pos..]
                    .find('<')
                    .map(|off| pos + off)
                    .unwrap_or(bytes.len());
                let raw_txt = &src[pos..next_lt];
                if !raw_txt.is_empty() {
                    let decoded = decode_xml_entities(raw_txt);
                    if !decoded.is_empty() {
                        budget.check_xml_nodes(nodes.len() + 1)?;
                        let parent_id = stack.last().map(|x| x.0).unwrap_or(root_id);
                        let tid = XmlNodeId(nodes.len());
                        nodes.push(XmlNode {
                            id: tid,
                            parent: Some(parent_id),
                            kind: XmlNodeKind::Text(decoded),
                            children: Vec::new(),
                        });
                        nodes[parent_id.0].children.push(tid);
                    }
                }
                pos = next_lt;
                continue;
            }

            if src[pos..].starts_with("<!--") {
                if let Some(end_off) = src[pos + 4..].find("-->") {
                    pos += 4 + end_off + 3;
                    continue;
                } else {
                    return Err(InteropError::MalformedXml(
                        "unclosed XML comment".to_string(),
                    ));
                }
            }

            if src[pos..].starts_with("<![CDATA[") {
                if let Some(end_off) = src[pos + 9..].find("]]>") {
                    let cdata = &src[pos + 9..pos + 9 + end_off];
                    if !cdata.is_empty() {
                        budget.check_xml_nodes(nodes.len() + 1)?;
                        let parent_id = stack.last().map(|x| x.0).unwrap_or(root_id);
                        let tid = XmlNodeId(nodes.len());
                        nodes.push(XmlNode {
                            id: tid,
                            parent: Some(parent_id),
                            kind: XmlNodeKind::Text(cdata.to_string()),
                            children: Vec::new(),
                        });
                        nodes[parent_id.0].children.push(tid);
                    }
                    pos += 9 + end_off + 3;
                    continue;
                } else {
                    return Err(InteropError::MalformedXml(
                        "unclosed CDATA section".to_string(),
                    ));
                }
            }

            if src[pos..].starts_with("<?") {
                if let Some(end_off) = src[pos + 2..].find("?>") {
                    pos += 2 + end_off + 2;
                    continue;
                } else {
                    return Err(InteropError::MalformedXml(
                        "unclosed processing instruction".to_string(),
                    ));
                }
            }

            if src[pos..].starts_with("<!") {
                let rem = &bytes[pos..];
                if rem.len() >= 15 && rem[..14].eq_ignore_ascii_case(b"<!doctype html") {
                    let gt_rel = rem.iter().position(|&b| b == b'>').ok_or_else(|| {
                        InteropError::MalformedXml("unclosed HTML5 DOCTYPE".to_string())
                    })?;
                    let tail = &rem[14..gt_rel];
                    if tail.iter().all(|b| b.is_ascii_whitespace()) {
                        pos += gt_rel + 1;
                        continue;
                    }
                }
                return Err(InteropError::MalformedXml(
                    "forbidden DTD subset or ENTITY declaration".to_string(),
                ));
            }

            let tag_end = find_tag_closing_gt(bytes, pos + 1).ok_or_else(|| {
                InteropError::MalformedXml("unclosed element angle bracket".to_string())
            })?;
            let inside = src[pos + 1..tag_end].trim();
            pos = tag_end + 1;

            if inside.is_empty() {
                continue;
            }

            if let Some(close_name_raw) = inside.strip_prefix('/') {
                let close_qname = close_name_raw.trim();
                let (_, close_local) = split_qname(close_qname);
                if html_mode {
                    let mut match_idx = None;
                    for idx in (1..stack.len()).rev() {
                        let (_, st_local) = split_qname(&stack[idx].1);
                        if stack[idx].1.eq_ignore_ascii_case(close_qname)
                            || st_local.eq_ignore_ascii_case(close_local)
                        {
                            match_idx = Some(idx);
                            break;
                        }
                    }
                    if let Some(idx) = match_idx {
                        stack.truncate(idx);
                    }
                } else if stack.len() > 1 {
                    let top_name = stack.last().map(|s| s.1.as_str()).unwrap_or("");
                    if !top_name.eq_ignore_ascii_case(close_qname) {
                        return Err(InteropError::MalformedXml(format!(
                            "mismatched closing tag </{}> while expecting </{}>",
                            close_qname, top_name
                        )));
                    }
                    stack.pop();
                } else {
                    return Err(InteropError::MalformedXml(format!(
                        "unexpected closing tag </{}> at root",
                        close_qname
                    )));
                }
                continue;
            }

            let self_closing = inside.ends_with('/');
            let header_body = if self_closing {
                inside[..inside.len() - 1].trim()
            } else {
                inside
            };

            let (qname, attrs) = parse_tag_name_and_attrs(header_body, budget)?;
            let (prefix, local) = split_qname(&qname);

            let next_depth = stack.len();
            budget.check_interop_xml_depth(next_depth)?;
            budget.check_xml_depth(next_depth)?;
            budget.check_xml_nodes(nodes.len() + 1)?;
            if next_depth > max_observed_depth {
                max_observed_depth = next_depth;
            }

            let parent_id = stack.last().map(|x| x.0).unwrap_or(root_id);
            let elem_id = XmlNodeId(nodes.len());
            nodes.push(XmlNode {
                id: elem_id,
                parent: Some(parent_id),
                kind: XmlNodeKind::Element {
                    qname: qname.clone(),
                    prefix: prefix.to_string(),
                    local: local.to_string(),
                    attrs,
                },
                children: Vec::new(),
            });
            nodes[parent_id.0].children.push(elem_id);

            let is_void = self_closing || (html_mode && is_html_void_tag(local));
            if !is_void {
                if html_mode
                    && (local.eq_ignore_ascii_case("script") || local.eq_ignore_ascii_case("style"))
                {
                    let close_pat = if local.eq_ignore_ascii_case("script") {
                        b"</script".as_slice()
                    } else {
                        b"</style".as_slice()
                    };
                    let rel_close_opt = bytes[pos..]
                        .windows(close_pat.len())
                        .position(|w| w.eq_ignore_ascii_case(close_pat));
                    if let Some(rel_close) = rel_close_opt {
                        let raw_inner = &src[pos..pos + rel_close];
                        if !raw_inner.is_empty() {
                            let tid = XmlNodeId(nodes.len());
                            nodes.push(XmlNode {
                                id: tid,
                                parent: Some(elem_id),
                                kind: XmlNodeKind::Text(raw_inner.to_string()),
                                children: Vec::new(),
                            });
                            nodes[elem_id.0].children.push(tid);
                        }
                        if let Some(gt_off) = src[pos + rel_close..].find('>') {
                            pos = pos + rel_close + gt_off + 1;
                        } else {
                            pos = bytes.len();
                        }
                    }
                } else {
                    stack.push((elem_id, qname));
                }
            }
        }

        if !html_mode && stack.len() > 1 {
            return Err(InteropError::MalformedXml(format!(
                "unclosed XML element <{}>",
                stack.last().map(|s| s.1.as_str()).unwrap_or("root")
            )));
        }

        Ok(Self {
            nodes,
            root: root_id,
            max_observed_depth,
        })
    }

    /// Executes `node` on `XmlArena`.
    pub fn node(&self, id: XmlNodeId) -> &XmlNode {
        &self.nodes[id.0]
    }

    /// Executes `children_of` on `XmlArena`.
    pub fn children_of(&self, id: XmlNodeId) -> &[XmlNodeId] {
        &self.nodes[id.0].children
    }

    /// Executes `collect_text` on `XmlArena`.
    pub fn collect_text(&self, id: XmlNodeId) -> String {
        let mut out = String::new();
        self.collect_text_into(id, &mut out);
        out
    }

    fn collect_text_into(&self, id: XmlNodeId, out: &mut String) {
        match &self.nodes[id.0].kind {
            XmlNodeKind::Text(t) => out.push_str(t),
            XmlNodeKind::Element { local, .. } => {
                if local.eq_ignore_ascii_case("br") {
                    out.push('\n');
                }
                for &ch in &self.nodes[id.0].children {
                    self.collect_text_into(ch, out);
                }
            }
            XmlNodeKind::DocumentRoot => {
                for &ch in &self.nodes[id.0].children {
                    self.collect_text_into(ch, out);
                }
            }
        }
    }

    /// Executes `find_first_local` on `XmlArena`.
    pub fn find_first_local(&self, start: XmlNodeId, target_local: &str) -> Option<XmlNodeId> {
        if self.nodes[start.0].is_element_local(target_local) {
            return Some(start);
        }
        for &ch in &self.nodes[start.0].children {
            if let Some(hit) = self.find_first_local(ch, target_local) {
                return Some(hit);
            }
        }
        None
    }

    /// Executes `find_all_local` on `XmlArena`.
    pub fn find_all_local(&self, start: XmlNodeId, target_local: &str, out: &mut Vec<XmlNodeId>) {
        if self.nodes[start.0].is_element_local(target_local) {
            out.push(start);
        }
        for &ch in &self.nodes[start.0].children {
            self.find_all_local(ch, target_local, out);
        }
    }
}

fn find_tag_closing_gt(bytes: &[u8], start: usize) -> Option<usize> {
    let mut in_quote: Option<u8> = None;
    let mut i = start;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = in_quote {
            if b == q {
                in_quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            in_quote = Some(b);
        } else if b == b'>' {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn parse_tag_name_and_attrs(
    header: &str,
    budget: &SecurityBudget,
) -> Result<(String, Vec<(String, String)>), InteropError> {
    let bytes = header.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'/' {
        i += 1;
    }
    if i == 0 {
        return Err(InteropError::MalformedXml(
            "empty element tag name".to_string(),
        ));
    }
    let qname = header[..i].to_string();
    let mut attrs = Vec::new();

    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let k_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
        {
            i += 1;
        }
        if i == k_start {
            break;
        }
        let key = header[k_start..i].to_string();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let val = if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let q = bytes[i];
                i += 1;
                let v_start = i;
                while i < bytes.len() && bytes[i] != q {
                    i += 1;
                }
                let raw_v = &header[v_start..i];
                if i < bytes.len() && bytes[i] == q {
                    i += 1;
                }
                decode_xml_entities(raw_v)
            } else {
                let v_start = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'/' {
                    i += 1;
                }
                decode_xml_entities(&header[v_start..i])
            }
        } else {
            key.clone()
        };
        budget.check_xml_attributes(attrs.len() + 1)?;
        attrs.push((key, val));
    }

    Ok((qname, attrs))
}

/// Represents `XmlWriter` (xml writer) in `xml_pull`.
#[derive(Debug, Clone, Default)]
pub struct XmlWriter {
    buf: String,
}

impl XmlWriter {
    /// Executes `with_xml_declaration` on `XmlWriter`.
    pub fn with_xml_declaration() -> Self {
        let mut buf = String::with_capacity(2048);
        buf.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n");
        Self { buf }
    }

    /// Creates a new `XmlWriter` instance.
    pub fn new() -> Self {
        Self {
            buf: String::with_capacity(2048),
        }
    }

    /// Executes `push_raw` on `XmlWriter`.
    pub fn push_raw(&mut self, raw: &str) {
        self.buf.push_str(raw);
    }

    /// Executes `open_tag` on `XmlWriter`.
    pub fn open_tag(&mut self, name: &str, attrs: &[(&str, &str)]) {
        self.buf.push('<');
        self.buf.push_str(name);
        for &(k, v) in attrs {
            self.buf.push(' ');
            self.buf.push_str(k);
            self.buf.push_str("=\"");
            self.buf.push_str(&escape_xml_attr(v));
            self.buf.push('"');
        }
        self.buf.push('>');
    }

    /// Executes `empty_tag` on `XmlWriter`.
    pub fn empty_tag(&mut self, name: &str, attrs: &[(&str, &str)]) {
        self.buf.push('<');
        self.buf.push_str(name);
        for &(k, v) in attrs {
            self.buf.push(' ');
            self.buf.push_str(k);
            self.buf.push_str("=\"");
            self.buf.push_str(&escape_xml_attr(v));
            self.buf.push('"');
        }
        self.buf.push_str("/>");
    }

    /// Executes `close_tag` on `XmlWriter`.
    pub fn close_tag(&mut self, name: &str) {
        self.buf.push_str("</");
        self.buf.push_str(name);
        self.buf.push('>');
    }

    /// Executes `text_elem` on `XmlWriter`.
    pub fn text_elem(&mut self, name: &str, attrs: &[(&str, &str)], text: &str) {
        self.open_tag(name, attrs);
        self.buf.push_str(&escape_xml_text(text));
        self.close_tag(name);
    }

    /// Executes `text` on `XmlWriter`.
    pub fn text(&mut self, text: &str) {
        self.buf.push_str(&escape_xml_text(text));
    }

    /// Converts `XmlWriter` using `into_string`.
    pub fn into_string(self) -> String {
        self.buf
    }

    /// Converts `XmlWriter` using `into_bytes`.
    pub fn into_bytes(self) -> Vec<u8> {
        self.buf.into_bytes()
    }
}

/// Represents `ZipOutEntry` (zip out entry) in `xml_pull`.
#[derive(Debug, Clone)]
pub struct ZipOutEntry {
    pub path: String,
    pub data: Vec<u8>,
    pub compress_deflate: bool,
}

impl ZipOutEntry {
    /// Executes `stored` on `ZipOutEntry`.
    pub fn stored(path: impl Into<String>, data: Vec<u8>) -> Self {
        Self {
            path: path.into(),
            data,
            compress_deflate: false,
        }
    }

    /// Executes `deflated` on `ZipOutEntry`.
    pub fn deflated(path: impl Into<String>, data: Vec<u8>) -> Self {
        Self {
            path: path.into(),
            data,
            compress_deflate: true,
        }
    }
}

/// Computes or performs `write_opc_ocf_zip` in `xml_pull`.
pub fn write_opc_ocf_zip(
    entries: &[ZipOutEntry],
    budget: &SecurityBudget,
) -> Result<Vec<u8>, InteropError> {
    budget.check_interop_archive_entries(entries.len())?;
    let mut out = Vec::with_capacity(entries.len() * 512);
    let mut central_dir = Vec::with_capacity(entries.len() * 96);

    for entry in entries {
        budget.check_entry_bytes(entry.data.len())?;
        let name_bytes = entry.path.as_bytes();
        let crc = crc32_ieee(&entry.data);
        let uncomp_len = entry.data.len() as u32;
        let (method, payload): (u16, Vec<u8>) = if entry.compress_deflate && !entry.data.is_empty()
        {
            let def = deflate_compress(&entry.data);
            if def.len() < entry.data.len() {
                (8u16, def)
            } else {
                (0u16, entry.data.clone())
            }
        } else {
            (0u16, entry.data.clone())
        };
        let comp_len = payload.len() as u32;
        let local_offset = out.len() as u32;

        out.extend_from_slice(&0x0403_4B50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0x0800u16.to_le_bytes());
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0x5998u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&comp_len.to_le_bytes());
        out.extend_from_slice(&uncomp_len.to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(&payload);

        central_dir.extend_from_slice(&0x0201_4B50u32.to_le_bytes());
        central_dir.extend_from_slice(&20u16.to_le_bytes());
        central_dir.extend_from_slice(&20u16.to_le_bytes());
        central_dir.extend_from_slice(&0x0800u16.to_le_bytes());
        central_dir.extend_from_slice(&method.to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes());
        central_dir.extend_from_slice(&0x5998u16.to_le_bytes());
        central_dir.extend_from_slice(&crc.to_le_bytes());
        central_dir.extend_from_slice(&comp_len.to_le_bytes());
        central_dir.extend_from_slice(&uncomp_len.to_le_bytes());
        central_dir.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes());
        central_dir.extend_from_slice(&0u32.to_le_bytes());
        central_dir.extend_from_slice(&local_offset.to_le_bytes());
        central_dir.extend_from_slice(name_bytes);
    }

    let cd_offset = out.len() as u32;
    let cd_size = central_dir.len() as u32;
    out.extend_from_slice(&central_dir);

    let count_u16 = entries.len().min(u16::MAX as usize) as u16;
    out.extend_from_slice(&0x0605_4B50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&count_u16.to_le_bytes());
    out.extend_from_slice(&count_u16.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());

    Ok(out)
}

/// Computes or performs `read_opc_ocf_zip` in `xml_pull`.
pub fn read_opc_ocf_zip(
    bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<BTreeMap<String, Vec<u8>>, InteropError> {
    let mut zip_budget = *budget;
    zip_budget.max_zip_entries = zip_budget
        .max_zip_entries
        .min(budget.max_interop_archive_entries);
    let raw_entries = read_zip_entries_with_budget(bytes, &zip_budget).map_err(|e| match e {
        pgx2_container::ContainerError::Budget(
            pgx2_contracts::BudgetViolation::ZipEntryCountExceeded { actual, .. },
        ) => InteropError::Budget(
            pgx2_contracts::BudgetViolation::InteropArchiveEntriesExceeded {
                actual,
                limit: budget.max_interop_archive_entries,
            },
        ),
        pgx2_container::ContainerError::Budget(b) => InteropError::Budget(b),
        other => InteropError::Container(other),
    })?;
    budget.check_interop_archive_entries(raw_entries.len())?;
    let mut map = BTreeMap::new();
    for (name, data) in raw_entries {
        if map.insert(name.clone(), data).is_some() {
            return Err(InteropError::MalformedXml(format!(
                "duplicate OPC/OCF ZIP member '{}'",
                name
            )));
        }
    }
    Ok(map)
}
