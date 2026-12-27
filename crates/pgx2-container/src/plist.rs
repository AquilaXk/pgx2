#![forbid(unsafe_code)]

//! Pure-Rust XML `Metadata/Properties.plist` parser, updater, and serializer.

use crate::{properties_plist_indicates_encrypted, ContainerError};
use pgx2_contracts::SecurityBudget;
use std::collections::BTreeMap;
use std::fmt::Write as _;

const MAX_PLIST_KEYS: usize = 512;

/// Declarative field updates applied when syncing `Metadata/Properties.plist` on package save.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PropertiesPlistUpdates {
    /// Updates `<key>pageCount</key><integer>...</integer>`.
    pub page_count: Option<u32>,
    /// Updates `<key>isMultiPage</key><true/>` or `<false/>`.
    pub is_multi_page: Option<bool>,
    /// Updates `<key>isEncrypted</key><true/>` or `<false/>`.
    pub is_encrypted: Option<bool>,
    /// Updates `<key>documentIdentifier</key><string>...</string>`.
    pub document_identifier: Option<String>,
    /// Updates `<key>revision</key><string>...</string>`.
    pub revision: Option<String>,
    /// Updates `<key>buildVersionHistory</key><array><string>...</string></array>`.
    pub build_version_history: Option<Vec<String>>,
    /// Additional custom string key-value overrides merged into the root `<dict>`.
    pub extra_strings: BTreeMap<String, String>,
}

impl PropertiesPlistUpdates {
    /// Creates an update set populating `pageCount` and deriving `isMultiPage` (`page_count > 1`).
    pub fn with_page_count(page_count: u32) -> Self {
        Self {
            page_count: Some(page_count),
            is_multi_page: Some(page_count > 1),
            ..Self::default()
        }
    }
}

fn xml_escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 8);
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn xml_unescape_basic(raw: &str) -> String {
    raw.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn contains_ascii_case_insensitive(haystack: &str, needle: &str) -> bool {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() || n.len() > h.len() {
        return false;
    }
    h.windows(n.len())
        .any(|w| w.iter().zip(n).all(|(&a, &b)| a.eq_ignore_ascii_case(&b)))
}

fn parse_top_level_xml_dict_entries(xml: &str) -> Result<BTreeMap<String, String>, ContainerError> {
    if contains_ascii_case_insensitive(xml, "<!entity") {
        return Err(ContainerError::ZipLimitExceeded(
            "XML plist DTD entity declaration rejected",
        ));
    }
    let Some(dict_open) = xml.find("<dict>") else {
        return Ok(BTreeMap::new());
    };
    let Some(dict_close) = xml.rfind("</dict>") else {
        return Err(ContainerError::InvalidZipSignature);
    };
    if dict_close < dict_open + 6 {
        return Err(ContainerError::InvalidZipSignature);
    }
    let body = &xml[dict_open + 6..dict_close];
    let mut entries: BTreeMap<String, String> = BTreeMap::new();
    let mut pos = 0usize;

    while pos < body.len() {
        let rest = &body[pos..];
        let trimmed_len = rest.len() - rest.trim_start().len();
        pos += trimmed_len;
        if pos >= body.len() {
            break;
        }
        let rem = &body[pos..];
        if rem.starts_with("<!--") {
            let Some(end_c) = rem.find("-->") else {
                return Err(ContainerError::InvalidZipSignature);
            };
            pos += end_c + 3;
            continue;
        }
        if !rem.starts_with("<key>") {
            return Err(ContainerError::InvalidZipSignature);
        }
        let Some(key_end_rel) = rem.find("</key>") else {
            return Err(ContainerError::InvalidZipSignature);
        };
        let key_raw = &rem[5..key_end_rel];
        let key = xml_unescape_basic(key_raw);
        pos += key_end_rel + 6;

        let after_key = &body[pos..];
        let ws = after_key.len() - after_key.trim_start().len();
        pos += ws;
        if pos >= body.len() {
            return Err(ContainerError::InvalidZipSignature);
        }
        let (val_xml, consumed) = consume_xml_value(&body[pos..])?;
        pos += consumed;

        if entries.len() >= MAX_PLIST_KEYS && !entries.contains_key(&key) {
            return Err(ContainerError::ZipLimitExceeded(
                "XML plist entry count exceeds limit",
            ));
        }
        entries.insert(key, val_xml.to_string());
    }
    Ok(entries)
}

fn consume_xml_value(src: &str) -> Result<(&str, usize), ContainerError> {
    if !src.starts_with('<') {
        return Err(ContainerError::InvalidZipSignature);
    }
    let Some(gt) = src.find('>') else {
        return Err(ContainerError::InvalidZipSignature);
    };
    let open_tag = &src[1..gt];
    if open_tag.ends_with('/') {
        return Ok((&src[..gt + 1], gt + 1));
    }
    let tag_name = open_tag
        .split_ascii_whitespace()
        .next()
        .unwrap_or("")
        .trim();
    if tag_name.is_empty() || !tag_name.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(ContainerError::InvalidZipSignature);
    }
    let open_prefix = format!("<{}", tag_name);
    let close_tag = format!("</{}>", tag_name);

    let mut depth = 1usize;
    let mut scan = gt + 1;
    while scan < src.len() {
        let tail = &src[scan..];
        if tail.starts_with(&close_tag) {
            depth -= 1;
            let end = scan + close_tag.len();
            if depth == 0 {
                return Ok((&src[..end], end));
            }
            scan = end;
            continue;
        }
        if tail.starts_with(&open_prefix) {
            let after_name = tail.as_bytes().get(open_prefix.len()).copied();
            if matches!(after_name, Some(b'>' | b' ' | b'/' | b'\t' | b'\n' | b'\r')) {
                let Some(sub_gt) = tail.find('>') else {
                    return Err(ContainerError::InvalidZipSignature);
                };
                let is_self_closing = tail[..sub_gt].trim_end().ends_with('/');
                if !is_self_closing {
                    depth += 1;
                    if depth > 64 {
                        return Err(ContainerError::ZipLimitExceeded(
                            "XML plist nesting depth limit",
                        ));
                    }
                }
                scan += sub_gt + 1;
                continue;
            }
        }
        let Some(ch) = tail.chars().next() else {
            break;
        };
        scan += ch.len_utf8();
    }
    Err(ContainerError::InvalidZipSignature)
}

/// Refreshes or synthesizes an XML `Metadata/Properties.plist` document bounded by `budget`.
///
/// Preserves existing unrelated `<dict>` entries from an XML plist input, rejects DTD entity
/// expansion fail-closed, and deterministically serializes updated fields (`pageCount`,
/// `isMultiPage`, `isEncrypted`, `documentIdentifier`, `revision`, `buildVersionHistory`).
#[doc(hidden)]
pub fn update_properties_plist_xml(
    existing: Option<&[u8]>,
    updates: &PropertiesPlistUpdates,
    budget: &SecurityBudget,
) -> Result<Vec<u8>, ContainerError> {
    budget.validate()?;
    let mut entries = BTreeMap::new();

    if let Some(raw) = existing {
        budget.check_entry_bytes(raw.len())?;
        if raw.starts_with(b"bplist00") {
            if properties_plist_indicates_encrypted(raw) {
                entries.insert("isEncrypted".to_string(), "<true/>".to_string());
            }
        } else if !raw.is_empty() {
            let xml = std::str::from_utf8(raw).map_err(|_| ContainerError::InvalidZipSignature)?;
            entries = parse_top_level_xml_dict_entries(xml)?;
        }
    }

    if let Some(pc) = updates.page_count {
        entries.insert(
            "pageCount".to_string(),
            format!("<integer>{}</integer>", pc),
        );
    }
    if let Some(multi) = updates.is_multi_page {
        entries.insert(
            "isMultiPage".to_string(),
            if multi { "<true/>" } else { "<false/>" }.to_string(),
        );
    }
    if let Some(enc) = updates.is_encrypted {
        entries.insert(
            "isEncrypted".to_string(),
            if enc { "<true/>" } else { "<false/>" }.to_string(),
        );
    }
    if let Some(ref doc_id) = updates.document_identifier {
        entries.insert(
            "documentIdentifier".to_string(),
            format!("<string>{}</string>", xml_escape(doc_id)),
        );
    }
    if let Some(ref rev) = updates.revision {
        entries.insert(
            "revision".to_string(),
            format!("<string>{}</string>", xml_escape(rev)),
        );
    }
    if let Some(ref history) = updates.build_version_history {
        let mut arr = String::from("<array>\n");
        for item in history {
            let _ = writeln!(arr, "\t\t<string>{}</string>", xml_escape(item));
        }
        arr.push_str("\t</array>");
        entries.insert("buildVersionHistory".to_string(), arr);
    }
    for (k, v) in &updates.extra_strings {
        if entries.len() >= MAX_PLIST_KEYS && !entries.contains_key(k) {
            return Err(ContainerError::ZipLimitExceeded(
                "XML plist entry count exceeds limit",
            ));
        }
        entries.insert(k.clone(), format!("<string>{}</string>", xml_escape(v)));
    }

    let mut out = String::with_capacity(512);
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str(
        "<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n",
    );
    out.push_str("<plist version=\"1.0\">\n<dict>\n");
    for (k, v) in &entries {
        let _ = writeln!(out, "\t<key>{}</key>", xml_escape(k));
        let _ = writeln!(out, "\t{}", v);
    }
    out.push_str("</dict>\n</plist>\n");

    let bytes = out.into_bytes();
    budget.check_entry_bytes(bytes.len())?;
    Ok(bytes)
}
