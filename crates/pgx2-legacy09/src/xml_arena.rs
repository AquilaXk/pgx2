#![forbid(unsafe_code)]

use pgx2_contracts::{BudgetViolation, SecurityBudget};
use std::collections::HashMap;

/// Represents `NodeId` (node id) in `xml_arena`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeId(pub u32);

/// Enumerates `XmlNodeKind` variants for `xml_arena`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XmlNodeKind {
    Element {
        prefix: String,
        local: String,
        attr_start: u32,
        attr_end: u32,
    },
    Text(String),
}

/// Represents `XmlNode` (xml node) in `xml_arena`.
#[derive(Debug, Clone)]
pub struct XmlNode {
    pub kind: XmlNodeKind,
    pub parent: Option<NodeId>,
    pub first_child: Option<NodeId>,
    pub last_child: Option<NodeId>,
    pub next_sibling: Option<NodeId>,
}

/// Represents `XmlAttr` (xml attr) in `xml_arena`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XmlAttr {
    pub prefix: String,
    pub local: String,
    pub value: String,
}

/// Enumerates `XmlParseError` variants for `xml_arena`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XmlParseError {
    EmptyDocument,
    UnexpectedEof(&'static str),
    MalformedTag(String),
    MismatchedClosingTag { expected: String, actual: String },
    Budget(BudgetViolation),
}

impl std::fmt::Display for XmlParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            XmlParseError::EmptyDocument => write!(f, "empty XML document"),
            XmlParseError::UnexpectedEof(ctx) => write!(f, "unexpected EOF while parsing {}", ctx),
            XmlParseError::MalformedTag(tag) => write!(f, "malformed XML tag: {}", tag),
            XmlParseError::MismatchedClosingTag { expected, actual } => {
                write!(
                    f,
                    "mismatched XML closing tag: expected </{}>, got </{}>",
                    expected, actual
                )
            }
            XmlParseError::Budget(b) => write!(f, "XML security budget exceeded: {}", b),
        }
    }
}

impl std::error::Error for XmlParseError {}

/// Represents `XmlArena` (xml arena) in `xml_arena`.
pub struct XmlArena {
    pub nodes: Vec<XmlNode>,
    pub attrs: Vec<XmlAttr>,
    pub root: NodeId,
    pub sfa_id_index: HashMap<String, NodeId>,
}

impl XmlArena {
    /// Executes `parse` on `XmlArena`.
    pub fn parse(src: &str, budget: &SecurityBudget) -> Result<Self, XmlParseError> {
        let bytes = src.as_bytes();
        let mut pos = 0usize;
        if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
            pos = 3;
        }

        let mut nodes: Vec<XmlNode> = Vec::with_capacity(256);
        let mut attrs: Vec<XmlAttr> = Vec::with_capacity(512);
        let mut sfa_id_index: HashMap<String, NodeId> = HashMap::new();
        let mut stack: Vec<(NodeId, String)> = Vec::with_capacity(32);
        let mut root_opt: Option<NodeId> = None;

        while pos < bytes.len() {
            if let Some(rel_lt) = memchr_byte(b'<', &bytes[pos..]) {
                if rel_lt > 0 {
                    let raw_txt = &src[pos..pos + rel_lt];
                    if let Some(&(parent_id, _)) = stack.last() {
                        if !raw_txt.is_empty() {
                            let decoded = unescape_xml_entities(raw_txt);
                            if !decoded.is_empty() {
                                budget
                                    .check_xml_nodes(nodes.len() + 1)
                                    .map_err(XmlParseError::Budget)?;
                                let tid = push_node(
                                    &mut nodes,
                                    XmlNodeKind::Text(decoded),
                                    Some(parent_id),
                                );
                                let _ = tid;
                            }
                        }
                    }
                    pos += rel_lt;
                }
            } else {
                break;
            }

            if pos + 1 >= bytes.len() {
                return Err(XmlParseError::UnexpectedEof("dangling '<'"));
            }

            if bytes[pos..].starts_with(b"<!--") {
                pos += 4;
                let end_comment = find_subslice(&bytes[pos..], b"-->")
                    .ok_or(XmlParseError::UnexpectedEof("unclosed XML comment"))?;
                pos += end_comment + 3;
                continue;
            }

            if bytes[pos..].starts_with(b"<![CDATA[") {
                pos += 9;
                let end_cdata = find_subslice(&bytes[pos..], b"]]>")
                    .ok_or(XmlParseError::UnexpectedEof("unclosed CDATA"))?;
                let cdata_str = src[pos..pos + end_cdata].to_string();
                if let Some(&(parent_id, _)) = stack.last() {
                    budget
                        .check_xml_nodes(nodes.len() + 1)
                        .map_err(XmlParseError::Budget)?;
                    let _ = push_node(&mut nodes, XmlNodeKind::Text(cdata_str), Some(parent_id));
                }
                pos += end_cdata + 3;
                continue;
            }

            if bytes[pos + 1] == b'?' {
                pos += 2;
                let end_pi = find_subslice(&bytes[pos..], b"?>")
                    .ok_or(XmlParseError::UnexpectedEof("unclosed XML declaration/PI"))?;
                pos += end_pi + 2;
                continue;
            }

            if bytes[pos + 1] == b'!' {
                return Err(XmlParseError::MalformedTag(
                    "forbidden DTD or ENTITY declaration".to_string(),
                ));
            }

            if bytes[pos + 1] == b'/' {
                pos += 2;
                let rel_gt = memchr_byte(b'>', &bytes[pos..])
                    .ok_or(XmlParseError::UnexpectedEof("unclosed end tag"))?;
                let close_qname = src[pos..pos + rel_gt].trim();
                pos += rel_gt + 1;
                let (_, open_qname) = stack
                    .pop()
                    .ok_or_else(|| XmlParseError::MalformedTag(close_qname.to_string()))?;
                if open_qname != close_qname {
                    return Err(XmlParseError::MismatchedClosingTag {
                        expected: open_qname,
                        actual: close_qname.to_string(),
                    });
                }
                continue;
            }

            pos += 1;
            let tag_start = pos;
            let mut in_quote: Option<u8> = None;
            while pos < bytes.len() {
                let b = bytes[pos];
                if let Some(q) = in_quote {
                    if b == q {
                        in_quote = None;
                    }
                } else if b == b'"' || b == b'\'' {
                    in_quote = Some(b);
                } else if b == b'>' {
                    break;
                }
                pos += 1;
            }
            if pos >= bytes.len() {
                return Err(XmlParseError::UnexpectedEof("unclosed start tag"));
            }
            let raw_tag = &src[tag_start..pos];
            pos += 1;

            let trimmed_tag = raw_tag.trim_end();
            let self_closing = trimmed_tag.ends_with('/');
            let tag_body = if self_closing {
                &trimmed_tag[..trimmed_tag.len() - 1]
            } else {
                trimmed_tag
            };

            let (qname, rest_attrs) = split_tag_name(tag_body)?;
            let (prefix, local) = split_qname(qname);

            let attr_start = attrs.len() as u32;
            let mut sfa_id_val: Option<String> = None;
            parse_attributes(rest_attrs, &mut attrs, &mut sfa_id_val, budget)?;
            let attr_end = attrs.len() as u32;

            budget
                .check_xml_nodes(nodes.len() + 1)
                .map_err(XmlParseError::Budget)?;
            budget
                .check_xml_depth(stack.len() + 1)
                .map_err(XmlParseError::Budget)?;

            let parent_id = stack.last().map(|&(id, _)| id);
            let nid = push_node(
                &mut nodes,
                XmlNodeKind::Element {
                    prefix: prefix.to_string(),
                    local: local.to_string(),
                    attr_start,
                    attr_end,
                },
                parent_id,
            );
            if root_opt.is_none() {
                root_opt = Some(nid);
            }
            if let Some(id_str) = sfa_id_val {
                sfa_id_index.insert(id_str, nid);
            }
            if !self_closing {
                stack.push((nid, qname.to_string()));
            }
        }

        if let Some((_, unclosed)) = stack.pop() {
            return Err(XmlParseError::MalformedTag(format!(
                "unclosed element {}",
                unclosed
            )));
        }
        let root = root_opt.ok_or(XmlParseError::EmptyDocument)?;
        Ok(Self {
            nodes,
            attrs,
            root,
            sfa_id_index,
        })
    }

    /// Executes `node` on `XmlArena`.
    #[inline]
    pub fn node(&self, id: NodeId) -> &XmlNode {
        &self.nodes[id.0 as usize]
    }

    /// Executes `element_names` on `XmlArena`.
    #[inline]
    pub fn element_names(&self, id: NodeId) -> Option<(&str, &str)> {
        match &self.node(id).kind {
            XmlNodeKind::Element { prefix, local, .. } => Some((prefix.as_str(), local.as_str())),
            XmlNodeKind::Text(_) => None,
        }
    }

    /// Returns whether `XmlArena` satisfies `is_element`.
    #[inline]
    pub fn is_element(&self, id: NodeId, local_expected: &str) -> bool {
        match &self.node(id).kind {
            XmlNodeKind::Element { local, .. } => local == local_expected,
            XmlNodeKind::Text(_) => false,
        }
    }

    /// Executes `attrs_of` on `XmlArena`.
    pub fn attrs_of(&self, id: NodeId) -> &[XmlAttr] {
        match &self.node(id).kind {
            XmlNodeKind::Element {
                attr_start,
                attr_end,
                ..
            } => &self.attrs[(*attr_start as usize)..(*attr_end as usize)],
            XmlNodeKind::Text(_) => &[],
        }
    }

    /// Executes `attr` on `XmlArena`.
    pub fn attr(&self, id: NodeId, local_name: &str) -> Option<&str> {
        self.attrs_of(id)
            .iter()
            .find(|a| a.local == local_name)
            .map(|a| a.value.as_str())
    }

    /// Executes `attr_ns` on `XmlArena`.
    pub fn attr_ns(&self, id: NodeId, prefix: &str, local_name: &str) -> Option<&str> {
        self.attrs_of(id)
            .iter()
            .find(|a| a.prefix == prefix && a.local == local_name)
            .map(|a| a.value.as_str())
    }

    /// Executes `attr_f32` on `XmlArena`.
    pub fn attr_f32(&self, id: NodeId, local_name: &str) -> Option<f32> {
        self.attr(id, local_name)
            .and_then(|s| s.trim().parse::<f32>().ok())
    }

    /// Executes `attr_u32` on `XmlArena`.
    pub fn attr_u32(&self, id: NodeId, local_name: &str) -> Option<u32> {
        self.attr(id, local_name)
            .and_then(|s| s.trim().parse::<u32>().ok())
    }

    /// Executes `attr_bool` on `XmlArena`.
    pub fn attr_bool(&self, id: NodeId, local_name: &str) -> Option<bool> {
        self.attr(id, local_name).and_then(|s| match s.trim() {
            "true" | "YES" | "yes" | "1" => Some(true),
            "false" | "NO" | "no" | "0" => Some(false),
            _ => None,
        })
    }

    /// Executes `children` on `XmlArena`.
    pub fn children(&self, id: NodeId) -> ChildIter<'_> {
        ChildIter {
            arena: self,
            cur: self.node(id).first_child,
        }
    }

    /// Executes `first_child_element` on `XmlArena`.
    pub fn first_child_element(&self, id: NodeId, local_name: &str) -> Option<NodeId> {
        self.children(id)
            .find(|&cid| self.is_element(cid, local_name))
    }

    /// Executes `resolve_ref_node` on `XmlArena`.
    pub fn resolve_ref_node(
        &self,
        mut id: NodeId,
        budget: &SecurityBudget,
    ) -> Result<NodeId, XmlParseError> {
        let mut hops = 0usize;
        while let Some((_, local)) = self.element_names(id) {
            if local.ends_with("-ref") {
                if let Some(idref) = self.attr(id, "IDREF") {
                    if let Some(&target) = self.sfa_id_index.get(idref) {
                        hops += 1;
                        budget
                            .check_idref_hops(hops)
                            .map_err(XmlParseError::Budget)?;
                        id = target;
                        continue;
                    }
                }
            }
            break;
        }
        Ok(id)
    }

    /// Executes `collect_text_deep` on `XmlArena`.
    pub fn collect_text_deep(&self, id: NodeId) -> String {
        let mut out = String::new();
        self.append_text_rec(id, &mut out);
        out
    }

    fn append_text_rec(&self, id: NodeId, out: &mut String) {
        match &self.node(id).kind {
            XmlNodeKind::Text(t) => out.push_str(t),
            XmlNodeKind::Element { local, .. } => {
                if local == "tab" {
                    out.push('\t');
                } else if local == "lnbr" {
                    out.push('\n');
                }
                for child in self.children(id) {
                    self.append_text_rec(child, out);
                }
            }
        }
    }
}

/// Represents `ChildIter` (child iter) in `xml_arena`.
pub struct ChildIter<'a> {
    arena: &'a XmlArena,
    cur: Option<NodeId>,
}

impl<'a> Iterator for ChildIter<'a> {
    type Item = NodeId;

    fn next(&mut self) -> Option<Self::Item> {
        let id = self.cur?;
        self.cur = self.arena.node(id).next_sibling;
        Some(id)
    }
}

fn push_node(nodes: &mut Vec<XmlNode>, kind: XmlNodeKind, parent: Option<NodeId>) -> NodeId {
    let nid = NodeId(nodes.len() as u32);
    nodes.push(XmlNode {
        kind,
        parent,
        first_child: None,
        last_child: None,
        next_sibling: None,
    });
    if let Some(pid) = parent {
        let prev_last = nodes[pid.0 as usize].last_child;
        if let Some(lid) = prev_last {
            nodes[lid.0 as usize].next_sibling = Some(nid);
        } else {
            nodes[pid.0 as usize].first_child = Some(nid);
        }
        nodes[pid.0 as usize].last_child = Some(nid);
    }
    nid
}

#[inline]
fn memchr_byte(needle: u8, hay: &[u8]) -> Option<usize> {
    hay.iter().position(|&b| b == needle)
}

#[inline]
fn find_subslice(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

fn split_tag_name(tag_body: &str) -> Result<(&str, &str), XmlParseError> {
    let trimmed = tag_body.trim_start();
    if trimmed.is_empty() {
        return Err(XmlParseError::MalformedTag("empty tag".to_string()));
    }
    let split_idx = trimmed
        .find(|c: char| c.is_ascii_whitespace())
        .unwrap_or(trimmed.len());
    Ok((&trimmed[..split_idx], &trimmed[split_idx..]))
}

#[inline]
fn split_qname(qname: &str) -> (&str, &str) {
    match qname.find(':') {
        Some(idx) => (&qname[..idx], &qname[idx + 1..]),
        None => ("", qname),
    }
}

fn parse_attributes(
    src: &str,
    out: &mut Vec<XmlAttr>,
    sfa_id_out: &mut Option<String>,
    budget: &SecurityBudget,
) -> Result<(), XmlParseError> {
    let bytes = src.as_bytes();
    let mut i = 0usize;
    let mut count = 0usize;

    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let name_start = i;
        while i < bytes.len() && bytes[i] != b'=' && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let qname = &src[name_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            return Err(XmlParseError::MalformedTag(format!(
                "missing '=' on attribute {}",
                qname
            )));
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || (bytes[i] != b'"' && bytes[i] != b'\'') {
            return Err(XmlParseError::MalformedTag(format!(
                "unquoted attribute {}",
                qname
            )));
        }
        let quote = bytes[i];
        i += 1;
        let val_start = i;
        while i < bytes.len() && bytes[i] != quote {
            i += 1;
        }
        if i >= bytes.len() {
            return Err(XmlParseError::UnexpectedEof("unclosed attribute quote"));
        }
        let val = unescape_xml_entities(&src[val_start..i]);
        i += 1;

        count += 1;
        budget
            .check_xml_attributes(count)
            .map_err(XmlParseError::Budget)?;

        let (prefix, local) = split_qname(qname);
        if local == "ID" && (prefix == "sfa" || prefix.is_empty()) {
            *sfa_id_out = Some(val.clone());
        }
        out.push(XmlAttr {
            prefix: prefix.to_string(),
            local: local.to_string(),
            value: val,
        });
    }
    Ok(())
}

/// Computes or performs `unescape_xml_entities` in `xml_arena`.
pub fn unescape_xml_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'&' {
            if let Some(rel_semi) = memchr_byte(b';', &bytes[i + 1..]) {
                let ent = &input[i + 1..i + 1 + rel_semi];
                let decoded = match ent {
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "amp" => Some('&'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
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
        let Some(ch) = input[i..].chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Computes or performs `escape_xml_text` in `xml_arena`.
pub fn escape_xml_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ if (ch as u32) < 0x20 && ch != '\t' && ch != '\n' && ch != '\r' => {}
            _ => out.push(ch),
        }
    }
    out
}

/// Computes or performs `escape_xml_attr` in `xml_arena`.
pub fn escape_xml_attr(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ if (ch as u32) < 0x20 && ch != '\t' && ch != '\n' && ch != '\r' => {}
            _ => out.push(ch),
        }
    }
    out
}
