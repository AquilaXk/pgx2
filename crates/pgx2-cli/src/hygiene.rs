#![forbid(unsafe_code)]

//! Repository hygiene, zero-dependency, and SHA-256 manifest verifier.

use pgx2_crypto::sha256_digest;
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) fn resolve_korean_fonts() -> (PathBuf, PathBuf) {
    let linux_reg = PathBuf::from("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc");
    let linux_bld = PathBuf::from("/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc");
    if linux_reg.exists() && linux_bld.exists() {
        return (linux_reg, linux_bld);
    }
    let mac_sd = PathBuf::from("/System/Library/Fonts/AppleSDGothicNeo.ttc");
    if mac_sd.exists() {
        return (mac_sd.clone(), mac_sd);
    }
    (linux_reg, linux_bld)
}

pub(crate) fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            if name == "target" || name == ".git" || name == "node_modules" || name == "coverage" {
                continue;
            }
        }
        if path.is_dir() {
            collect_files(&path, out)?;
        } else {
            out.push(path);
        }
    }
    Ok(())
}

pub(crate) struct HygieneAuditReport {
    pub(crate) files_audited: usize,
    pub(crate) rust_files: usize,
    pub(crate) prod_code_loc: usize,
    pub(crate) test_code_loc: usize,
    pub(crate) verified_fixtures: usize,
    pub(crate) real_single_docs: usize,
    pub(crate) real_templates: usize,
    pub(crate) real_dir_bundles: usize,
    pub(crate) bundle_member_files: usize,
    pub(crate) synthetic_docs: usize,
    pub(crate) lock_workspace_packages: usize,
}

fn sha256_hex_bytes(data: &[u8]) -> String {
    let digest = sha256_digest(data);
    let mut s = String::with_capacity(64);
    for b in digest {
        s.push_str(&format!("{:02x}", b));
    }
    s
}

fn find_unquoted_comment_line(src: &str) -> Option<usize> {
    for (idx, line) in src.lines().enumerate() {
        let bytes = line.as_bytes();
        let mut i = 0usize;
        let mut in_str = false;
        while i < bytes.len() {
            let b = bytes[i];
            if in_str {
                if b == b'\\' {
                    i += 2;
                    continue;
                }
                if b == b'"' {
                    in_str = false;
                }
                i += 1;
            } else {
                if b == b'"' {
                    in_str = true;
                    i += 1;
                    continue;
                }
                if i + 1 < bytes.len() && b == b'/' && bytes[i + 1] == b'*' {
                    return Some(idx + 1);
                }
                if i + 1 < bytes.len() && b == b'/' && bytes[i + 1] == b'/' {
                    let is_rustdoc = i + 2 < bytes.len()
                        && (bytes[i + 2] == b'/' || bytes[i + 2] == b'!')
                        && !(i + 3 < bytes.len() && bytes[i + 2] == b'/' && bytes[i + 3] == b'/');
                    if is_rustdoc {
                        break;
                    }
                    return Some(idx + 1);
                }
                i += 1;
            }
        }
    }
    None
}

fn has_top_level_forbid_unsafe_attr(src: &str, allow_wasm_cfg_attr: bool) -> bool {
    for line in src.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with("///") || t.starts_with("//!") {
            continue;
        }
        if t == "#![forbid(unsafe_code)]" {
            return true;
        }
        if allow_wasm_cfg_attr
            && t == "#![cfg_attr(not(target_arch = \"wasm32\"), forbid(unsafe_code))]"
        {
            return true;
        }
        if !t.starts_with("#![") {
            break;
        }
    }
    false
}

fn scan_rust_code_metrics(path: &Path, src: &str) -> (usize, usize, Option<usize>, Option<usize>) {
    let path_str = path.to_string_lossy();
    let is_pure_test_file =
        path_str.contains("/tests/") || path_str.contains("pgx2-conformance/src/wave");
    let mut prod_loc = 0usize;
    let mut test_loc = 0usize;
    let mut in_cfg_test = is_pure_test_file;
    let mut cfg_test_pending = false;
    let mut cfg_brace_depth: i32 = 0;
    let mut prod_unwrap_line: Option<usize> = None;
    let mut unsafe_line: Option<usize> = None;

    for (idx, raw_line) in src.lines().enumerate() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }
        if !is_pure_test_file && trimmed.starts_with("#[cfg(test)]") {
            cfg_test_pending = true;
            test_loc += 1;
            continue;
        }
        let open_braces = trimmed.bytes().filter(|&b| b == b'{').count() as i32;
        let close_braces = trimmed.bytes().filter(|&b| b == b'}').count() as i32;
        if cfg_test_pending {
            in_cfg_test = true;
            cfg_test_pending = false;
            cfg_brace_depth = open_braces - close_braces;
            test_loc += 1;
            if cfg_brace_depth <= 0 && (open_braces > 0 || trimmed.ends_with(';')) {
                in_cfg_test = false;
                cfg_brace_depth = 0;
            }
            continue;
        }
        if in_cfg_test {
            test_loc += 1;
            if !is_pure_test_file {
                cfg_brace_depth += open_braces - close_braces;
                if cfg_brace_depth <= 0 {
                    in_cfg_test = false;
                    cfg_brace_depth = 0;
                }
            }
        } else {
            prod_loc += 1;
            let unquoted = strip_double_quoted_literals(trimmed);
            if prod_unwrap_line.is_none()
                && (unquoted.contains(".unwrap()")
                    || unquoted.contains(".expect(")
                    || unquoted.contains("todo!(")
                    || unquoted.contains("unimplemented!("))
            {
                prod_unwrap_line = Some(idx + 1);
            }
            if unsafe_line.is_none()
                && (unquoted.contains("unsafe {")
                    || unquoted.contains("unsafe fn ")
                    || unquoted.contains("unsafe impl ")
                    || unquoted.contains("unsafe trait "))
            {
                unsafe_line = Some(idx + 1);
            }
        }
    }
    (prod_loc, test_loc, prod_unwrap_line, unsafe_line)
}

fn strip_double_quoted_literals(line: &str) -> String {
    let bytes = line.as_bytes();
    let mut out = String::with_capacity(line.len());
    let mut i = 0usize;
    let mut in_str = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_str = false;
            }
            i += 1;
        } else if b == b'"' {
            in_str = true;
            i += 1;
        } else {
            out.push(b as char);
            i += 1;
        }
    }
    out
}

pub(crate) fn verify_hygiene(root: &Path) -> Result<HygieneAuditReport, String> {
    for required in &[
        "docs/ARCHITECTURE_SPEC.md",
        "PROVENANCE.md",
        "Cargo.lock",
        "fixtures/samples/THIRD_PARTY_NOTICES.md",
        "fixtures/samples/MANIFEST.sha256.tsv",
        "specs/01-container-and-snappy.md",
        "specs/02-iwa-wire-and-object-graph.md",
        "specs/03-tables-query-and-pixel-layout.md",
        "specs/04-floating-shapes-and-multicolumn.md",
        "specs/05-contracts-crypto-and-legacy09.md",
        "specs/06-font-and-opentype-shaping.md",
        "specs/07-image-codecs-and-tsdrawables.md",
        "specs/08-dual-mode-pagination-masters-threads-and-toc.md",
        "specs/09-tst-v5-bnc-tables-and-calc-engine.md",
        "specs/10-tscharts-and-equationkit.md",
        "specs/11-subpixel-rasterizer-and-pdf17.md",
        "specs/12-docx-html5-epub3-interop-and-bloom256-wand.md",
        "specs/13-zero-unsafe-ffi-handle-arena-and-wasm-command-buffer.md",
        "specs/14-differential-torture-corpus-and-v1-production-freeze.md",
    ] {
        let p = root.join(required);
        let meta = fs::metadata(&p).map_err(|_| format!("missing required file: {}", required))?;
        if meta.len() == 0 {
            return Err(format!("empty required file: {}", required));
        }
    }

    let lock_src = fs::read_to_string(root.join("Cargo.lock"))
        .map_err(|e| format!("failed reading Cargo.lock: {}", e))?;
    let mut lock_workspace_packages = 0usize;
    for (idx, line) in lock_src.lines().enumerate() {
        let t = line.trim();
        if t == "[[package]]" {
            lock_workspace_packages += 1;
        }
        if t.starts_with("source =") || t.starts_with("source=") || t.starts_with("checksum =") {
            return Err(format!(
                "external dependency found in Cargo.lock at line {}: {}",
                idx + 1,
                t
            ));
        }
    }
    if lock_workspace_packages == 0 {
        return Err("Cargo.lock contains 0 packages".to_string());
    }

    let manifest_src = fs::read_to_string(root.join("fixtures/samples/MANIFEST.sha256.tsv"))
        .map_err(|e| format!("failed reading fixtures/samples/MANIFEST.sha256.tsv: {}", e))?;
    let mut verified_fixtures = 0usize;
    let mut real_single_docs = 0usize;
    let mut real_templates = 0usize;
    let mut bundle_member_files = 0usize;
    let mut synthetic_docs = 0usize;
    let mut dir_bundle_roots: std::collections::BTreeSet<String> =
        std::collections::BTreeSet::new();
    for (idx, line) in manifest_src.lines().enumerate() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') || (idx == 0 && t.starts_with("sha256\t")) {
            continue;
        }
        let cols: Vec<&str> = t.split('\t').collect();
        if cols.len() < 3 {
            return Err(format!("malformed MANIFEST.sha256.tsv row {}", idx + 1));
        }
        let expected_sha = cols[0].trim();
        let rel_path = cols[1].trim();
        let expected_len: usize = cols[2]
            .trim()
            .parse()
            .map_err(|_| format!("invalid byte length on manifest row {}", idx + 1))?;
        let full_path = root.join(rel_path);
        let bytes = fs::read(&full_path)
            .map_err(|_| format!("missing fixture in manifest: {}", rel_path))?;
        if bytes.len() != expected_len {
            return Err(format!(
                "byte length mismatch for {}: actual {} != manifest {}",
                rel_path,
                bytes.len(),
                expected_len
            ));
        }
        let actual_sha = sha256_hex_bytes(&bytes);
        if actual_sha != expected_sha {
            return Err(format!(
                "SHA-256 mismatch for {}: actual {} != manifest {}",
                rel_path, actual_sha, expected_sha
            ));
        }
        let kind = cols.get(5).map(|s| s.trim()).unwrap_or_else(|| {
            if rel_path.starts_with("fixtures/samples/synthetic/") {
                "synthetic-doc"
            } else if rel_path.contains(".pages/") {
                "real-bundle-member"
            } else if rel_path.ends_with(".template") {
                "real-template"
            } else {
                "real-doc"
            }
        });
        match kind {
            "real-doc" => real_single_docs += 1,
            "real-template" => real_templates += 1,
            "real-bundle-member" => {
                bundle_member_files += 1;
                if let Some(pos) = rel_path.find(".pages/") {
                    dir_bundle_roots.insert(rel_path[..pos + 6].to_string());
                }
            }
            "synthetic-doc" => synthetic_docs += 1,
            other => {
                return Err(format!(
                    "unknown manifest kind '{}' on row {}",
                    other,
                    idx + 1
                ));
            }
        }
        verified_fixtures += 1;
    }
    let real_dir_bundles = dir_bundle_roots.len();
    let total_real_documents = real_single_docs + real_dir_bundles + real_templates;
    if total_real_documents < 20 {
        return Err(format!(
            "expected >= 20 SHA-256 verified real documents, found {}",
            total_real_documents
        ));
    }

    let mut files = Vec::new();
    collect_files(root, &mut files).map_err(|e| e.to_string())?;
    let mut prod_code_loc = 0usize;
    let mut test_code_loc = 0usize;
    let mut rust_files = 0usize;

    for f in &files {
        let ext = f.extension().and_then(|e| e.to_str()).unwrap_or("");
        if ext == "proto" {
            return Err(format!("forbidden .proto schema found: {}", f.display()));
        }
        if ext == "rs" {
            rust_files += 1;
            let src = fs::read_to_string(f).map_err(|e| e.to_string())?;
            let path_norm = f.to_string_lossy().replace('\\', "/");
            let allow_wasm_cfg_attr = path_norm.ends_with("crates/pgx2-wasm/src/lib.rs")
                || path_norm.ends_with("crates/pgx2-wasm/src/wasm_abi.rs");
            if !has_top_level_forbid_unsafe_attr(&src, allow_wasm_cfg_attr) {
                return Err(format!(
                    "missing top-level #![forbid(unsafe_code)] in {}",
                    f.display()
                ));
            }
            if let Some(ln) = find_unquoted_comment_line(&src) {
                return Err(format!(
                    "narrating comment found in {} at line {}",
                    f.display(),
                    ln
                ));
            }
            let (p_loc, t_loc, unwrap_ln, unsafe_ln) = scan_rust_code_metrics(f, &src);
            prod_code_loc += p_loc;
            test_code_loc += t_loc;
            if let Some(ln) = unwrap_ln {
                return Err(format!(
                    "forbidden prod unwrap/expect/todo macro in {} at line {}",
                    f.display(),
                    ln
                ));
            }
            if let Some(ln) = unsafe_ln {
                return Err(format!(
                    "forbidden unsafe block/item in {} at line {}",
                    f.display(),
                    ln
                ));
            }
        }
        if f.file_name().and_then(|n| n.to_str()) == Some("Cargo.toml") {
            let path_norm = f.to_string_lossy().replace('\\', "/");
            let is_fuzz_manifest = path_norm.ends_with("/fuzz/Cargo.toml")
                || path_norm == "fuzz/Cargo.toml"
                || path_norm == "./fuzz/Cargo.toml";
            let content = fs::read_to_string(f).map_err(|e| e.to_string())?;
            let mut in_deps = false;
            for (li, line) in content.lines().enumerate() {
                let trimmed = line.trim();
                if trimmed.starts_with('[') {
                    in_deps = trimmed == "[dependencies]"
                        || trimmed == "[dev-dependencies]"
                        || trimmed == "[build-dependencies]";
                    continue;
                }
                let allowed_fuzz_dep = is_fuzz_manifest && trimmed.starts_with("libfuzzer-sys");
                if in_deps
                    && !trimmed.is_empty()
                    && !trimmed.starts_with('#')
                    && !allowed_fuzz_dep
                    && !trimmed.contains("path =")
                    && !trimmed.contains("path=")
                    && !trimmed.contains("workspace = true")
                    && !trimmed.contains("workspace=true")
                {
                    return Err(format!(
                        "external Cargo.toml dependency in {} line {}: {}",
                        f.display(),
                        li + 1,
                        trimmed
                    ));
                }
            }
        }
    }
    Ok(HygieneAuditReport {
        files_audited: files.len(),
        rust_files,
        prod_code_loc,
        test_code_loc,
        verified_fixtures,
        real_single_docs,
        real_templates,
        real_dir_bundles,
        bundle_member_files,
        synthetic_docs,
        lock_workspace_packages,
    })
}
