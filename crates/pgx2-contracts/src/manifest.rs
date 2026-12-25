#![forbid(unsafe_code)]

use crate::budget::SecurityBudget;

/// Enumerates `ContainerFormatKind` variants for `manifest`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ContainerFormatKind {
    ModernIwaFlatZip,
    ModernIwaNestedZip,
    ModernIwaPackageDir,
    EncryptedIwpv2Zip,
    EncryptedIwpv2PackageDir,
    EncryptedLegacy09Zip,
    LegacyPages09XmlZip,
    LegacyPages09XmlGzZip,
    LegacyPages09PackageDir,
    MacOsAlias,
    UnknownBinary,
}

impl ContainerFormatKind {
    /// Returns whether `ContainerFormatKind` satisfies `is_encrypted`.
    pub const fn is_encrypted(self) -> bool {
        matches!(
            self,
            ContainerFormatKind::EncryptedIwpv2Zip
                | ContainerFormatKind::EncryptedIwpv2PackageDir
                | ContainerFormatKind::EncryptedLegacy09Zip
        )
    }

    /// Returns whether `ContainerFormatKind` satisfies `is_legacy_09`.
    pub const fn is_legacy_09(self) -> bool {
        matches!(
            self,
            ContainerFormatKind::LegacyPages09XmlZip
                | ContainerFormatKind::LegacyPages09XmlGzZip
                | ContainerFormatKind::LegacyPages09PackageDir
                | ContainerFormatKind::EncryptedLegacy09Zip
        )
    }

    /// Returns whether `ContainerFormatKind` satisfies `is_modern_iwa`.
    pub const fn is_modern_iwa(self) -> bool {
        matches!(
            self,
            ContainerFormatKind::ModernIwaFlatZip
                | ContainerFormatKind::ModernIwaNestedZip
                | ContainerFormatKind::ModernIwaPackageDir
                | ContainerFormatKind::EncryptedIwpv2Zip
                | ContainerFormatKind::EncryptedIwpv2PackageDir
        )
    }

    /// Executes `short_code` on `ContainerFormatKind`.
    pub const fn short_code(self) -> &'static str {
        match self {
            ContainerFormatKind::ModernIwaFlatZip => "iwa13-flat-zip",
            ContainerFormatKind::ModernIwaNestedZip => "iwa13-nested-zip",
            ContainerFormatKind::ModernIwaPackageDir => "iwa13-pkg-dir",
            ContainerFormatKind::EncryptedIwpv2Zip => "iwpv2-aes128-zip",
            ContainerFormatKind::EncryptedIwpv2PackageDir => "iwpv2-aes128-dir",
            ContainerFormatKind::EncryptedLegacy09Zip => "iwork09-enc-zip",
            ContainerFormatKind::LegacyPages09XmlZip => "pages09-xml-zip",
            ContainerFormatKind::LegacyPages09XmlGzZip => "pages09-xmlgz-zip",
            ContainerFormatKind::LegacyPages09PackageDir => "pages09-pkg-dir",
            ContainerFormatKind::MacOsAlias => "macos-alias",
            ContainerFormatKind::UnknownBinary => "unknown-binary",
        }
    }
}

/// Enumerates `WaveStatus` variants for `manifest`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaveStatus {
    Completed,
    Active,
    Planned,
}

/// Represents `WaveDescriptor` (wave descriptor) in `manifest`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WaveDescriptor {
    pub wave: u8,
    pub title: &'static str,
    pub crates: &'static [&'static str],
    pub target_cumulative_loc: usize,
    pub status: WaveStatus,
}

/// Represents `CliCommandSpec` (cli command spec) in `manifest`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CliCommandSpec {
    pub name: &'static str,
    pub wave_introduced: u8,
    pub summary: &'static str,
}

/// Represents `EngineCapabilityManifest` (engine capability manifest) in `manifest`.
#[derive(Debug, Clone)]
pub struct EngineCapabilityManifest {
    pub engine_version: &'static str,
    pub abi_version_hex: u32,
    pub zero_external_crates: bool,
    pub forbid_unsafe_code: bool,
    pub active_wave: u8,
    pub total_waves: u8,
    pub waves: Vec<WaveDescriptor>,
    pub commands: Vec<CliCommandSpec>,
}

impl EngineCapabilityManifest {
    /// Executes `current` on `EngineCapabilityManifest`.
    pub fn current() -> Self {
        Self {
            engine_version: "1.0.0",
            abi_version_hex: 0x0100_0000,
            zero_external_crates: true,
            forbid_unsafe_code: true,
            active_wave: 10,
            total_waves: 10,
            waves: vec![
                WaveDescriptor {
                    wave: 0,
                    title: "Core IWA/Snappy/Wire/Model/Edit/Layout/Query Baseline",
                    crates: &[
                        "pgx2-snappy",
                        "pgx2-wire",
                        "pgx2-container",
                        "pgx2-model",
                        "pgx2-edit",
                        "pgx2-layout",
                        "pgx2-query",
                        "pgx2",
                        "pgx2-cli",
                        "pgx2-conformance",
                    ],
                    target_cumulative_loc: 16_638,
                    status: WaveStatus::Completed,
                },
                WaveDescriptor {
                    wave: 1,
                    title: "Foundational Contracts, .iwpv2 AES/PBKDF2 Crypto & Legacy Pages '09 XML Engine",
                    crates: &["pgx2-contracts", "pgx2-crypto", "pgx2-legacy09"],
                    target_cumulative_loc: 28_000,
                    status: WaveStatus::Completed,
                },
                WaveDescriptor {
                    wave: 2,
                    title: "Pure-Rust TrueType/CFF Font Loader & OpenType GPOS/GSUB/BiDi/Vertical Shaper",
                    crates: &["pgx2-font", "pgx2-shaping"],
                    target_cumulative_loc: 46_000,
                    status: WaveStatus::Completed,
                },
                WaveDescriptor {
                    wave: 3,
                    title: "Image Codecs (PNG/JPEG/TIFF/GIF) & TSDrawables Bezier/Polygon-Wrap Engine",
                    crates: &["pgx2-image", "pgx2-drawable"],
                    target_cumulative_loc: 66_000,
                    status: WaveStatus::Completed,
                },
                WaveDescriptor {
                    wave: 4,
                    title: "Dual-Mode WP/PageLayout Pagination, Section Masters, Linked Frames & TOC",
                    crates: &["pgx2-model", "pgx2-layout", "pgx2-query"],
                    target_cumulative_loc: 86_000,
                    status: WaveStatus::Completed,
                },
                WaveDescriptor {
                    wave: 5,
                    title: "Full 32B V5 BNC Table Serializer & TSCalculationEngine 250+ Formula DAG",
                    crates: &["pgx2-table", "pgx2-calc"],
                    target_cumulative_loc: 112_000,
                    status: WaveStatus::Completed,
                },
                WaveDescriptor {
                    wave: 6,
                    title: "TSCharts 2D/Dual-Axis Vector Charts & EquationKit LaTeX/MathML Typesetter",
                    crates: &["pgx2-chart", "pgx2-equation"],
                    target_cumulative_loc: 134_000,
                    status: WaveStatus::Completed,
                },
                WaveDescriptor {
                    wave: 7,
                    title: "Pure-Rust 4x4 Subpixel POPCNT Rasterizer, Parallel PNG & Native PDF 1.7 Writer",
                    crates: &["pgx2-raster", "pgx2-pdf"],
                    target_cumulative_loc: 154_000,
                    status: WaveStatus::Completed,
                },
                WaveDescriptor {
                    wave: 8,
                    title: "DOCX/HTML5/EPUB 3 Interop & 3rd-Gen Bloom256+WAND Multi-Doc Query Engine",
                    crates: &["pgx2-interop", "pgx2-query"],
                    target_cumulative_loc: 172_000,
                    status: WaveStatus::Completed,
                },
                WaveDescriptor {
                    wave: 9,
                    title: "Zero-Unsafe Handle-Isolated C-ABI FFI & wasm32 Canvas2D/WebGPU Backend",
                    crates: &["pgx2-ffi", "pgx2-wasm"],
                    target_cumulative_loc: 185_000,
                    status: WaveStatus::Completed,
                },
                WaveDescriptor {
                    wave: 10,
                    title: "Full Public Multi-Repo & Torture Corpus Differential Regression Suite",
                    crates: &["pgx2-corpus", "pgx2-conformance"],
                    target_cumulative_loc: 200_000,
                    status: WaveStatus::Completed,
                },
            ],
            commands: vec![
                CliCommandSpec {
                    name: "verify-cleanroom",
                    wave_introduced: 0,
                    summary: "Verify 0 .proto schemas, 0 unsafe blocks, 0 comments, 0 external crates",
                },
                CliCommandSpec {
                    name: "bench",
                    wave_introduced: 0,
                    summary: "Run 7-iteration interleaved bit, crypto, font/shaping, image, drawable-wrap, layout, and query benchmarks",
                },
                CliCommandSpec {
                    name: "render-sample",
                    wave_introduced: 0,
                    summary: "Render any modern IWA or legacy Pages '09 document to pixel-grid SVGs and Markdown",
                },
                CliCommandSpec {
                    name: "render-showcase",
                    wave_introduced: 0,
                    summary: "Build and render multi-column floating-shape & vector/image wrap showcase document",
                },
                CliCommandSpec {
                    name: "inspect",
                    wave_introduced: 1,
                    summary: "Classify container generation, encryption metadata, hints, and member statistics",
                },
                CliCommandSpec {
                    name: "encrypt",
                    wave_introduced: 1,
                    summary: "Encrypt a .pages archive with .iwpv2 PBKDF2-HMAC-SHA1 and per-member AES-128-CBC",
                },
                CliCommandSpec {
                    name: "decrypt",
                    wave_introduced: 1,
                    summary: "Verify .iwpv2 password and decrypt encrypted .pages archive members",
                },
                CliCommandSpec {
                    name: "migrate-09",
                    wave_introduced: 1,
                    summary: "Migrate legacy Pages '09 index.xml / index.xml.gz bundle to modern IWA .pages",
                },
                CliCommandSpec {
                    name: "export-09",
                    wave_introduced: 1,
                    summary: "Export modern IWA .pages document to legacy Pages '09 index.xml.gz bundle",
                },
                CliCommandSpec {
                    name: "roadmap",
                    wave_introduced: 1,
                    summary: "Print structured Wave 0..10 production architecture status table",
                },
                CliCommandSpec {
                    name: "inspect-font",
                    wave_introduced: 2,
                    summary: "Inspect SFNT/TTC faces, 64-bit table bitmask, axes, vertical metrics, and outlines",
                },
                CliCommandSpec {
                    name: "shape-text",
                    wave_introduced: 2,
                    summary: "Shape Unicode/BiDi/vertical text via GSUB/GPOS/AAT and emit glyph positions or SVG paths",
                },
                CliCommandSpec {
                    name: "inspect-image",
                    wave_introduced: 3,
                    summary: "Probe or decode PNG/JPEG/TIFF/GIF image headers, EXIF orientation, pixels, and 64-bit alpha contours",
                },
                CliCommandSpec {
                    name: "inspect-drawables",
                    wave_introduced: 3,
                    summary: "Inspect TSDrawables shapes, Bezier paths, embedded media, groups, connectors, and contour-wrap bands",
                },
                CliCommandSpec {
                    name: "inspect-layout",
                    wave_introduced: 4,
                    summary: "Inspect dual-mode WP/PageLayout pagination, section masters, linked text threads, TOC, and spreads",
                },
                CliCommandSpec {
                    name: "inspect-table",
                    wave_introduced: 5,
                    summary: "Inspect TST V5 BNC tables, merged cells, conditional formats, sort/filter bitsets, and evaluate 255+ TSCE formulas",
                },
                CliCommandSpec {
                    name: "inspect-chart",
                    wave_introduced: 6,
                    summary: "Inspect TSCharts 2D, stacked, pie/donut, scatter/bubble, radar, and dual-axis combo vector charts and render SVG",
                },
                CliCommandSpec {
                    name: "render-equation",
                    wave_introduced: 6,
                    summary: "Parse LaTeX or MathML equations via EquationKit Knuth TeX box typesetter and emit MathML or SVG",
                },
                CliCommandSpec {
                    name: "render-png",
                    wave_introduced: 7,
                    summary: "Rasterize Pages documents to RGBA8 PNG images at 72/96/144/300 PPI via 4x4 subpixel POPCNT scanline AA",
                },
                CliCommandSpec {
                    name: "export-pdf",
                    wave_introduced: 7,
                    summary: "Export Pages documents to native ISO 32000-1 PDF 1.7 with searchable ToUnicode CMap, vector graphics, links, and outlines",
                },
                CliCommandSpec {
                    name: "export-docx",
                    wave_introduced: 8,
                    summary: "Export Pages documents to ECMA-376 OOXML .docx with styles, numbering, hyperlinks, footnotes, tables, and OMML math",
                },
                CliCommandSpec {
                    name: "import-docx",
                    wave_introduced: 8,
                    summary: "Import ECMA-376 OOXML .docx documents with headings, runs, links, footnotes, tables, and OMML math into .pages",
                },
                CliCommandSpec {
                    name: "export-html5",
                    wave_introduced: 8,
                    summary: "Export Pages documents to self-contained semantic HTML5 with @page print CSS, inline SVG charts, and MathML 3",
                },
                CliCommandSpec {
                    name: "import-html5",
                    wave_introduced: 8,
                    summary: "Import semantic HTML5 documents with CSS styles, tables, inline SVG, and MathML 3 into .pages",
                },
                CliCommandSpec {
                    name: "export-epub3",
                    wave_introduced: 8,
                    summary: "Export Pages documents to W3C EPUB 3.3 packages with OCF mimetype, OPF 3.0 manifest/spine, XHTML5 chapters, and nav TOC",
                },
                CliCommandSpec {
                    name: "import-epub3",
                    wave_introduced: 8,
                    summary: "Import W3C EPUB 3.3 OCF packages with OPF 3.0 spine chapters and MathML into .pages",
                },
                CliCommandSpec {
                    name: "query-corpus",
                    wave_introduced: 8,
                    summary: "Index and search multi-document .pages corpora via 3rd-gen 256-bit Bloom256 filter and Block-Max WAND BM25 top-K engine",
                },
                CliCommandSpec {
                    name: "emit-c-header",
                    wave_introduced: 9,
                    summary: "Emit deterministic C11 pgx2.h header for zero-unsafe generational u64 handle arena FFI bindings",
                },
                CliCommandSpec {
                    name: "compile-wasm-cmds",
                    wave_introduced: 9,
                    summary: "Compile a Pages document page into a PGXW binary Canvas2D/WebGPU command buffer and verify replay checksum",
                },
                CliCommandSpec {
                    name: "fuzz-corpus",
                    wave_introduced: 10,
                    summary: "Run deterministic 12-operator structure-aware adversarial mutation fuzzer verifying zero panics and fail-closed bounds",
                },
                CliCommandSpec {
                    name: "audit-easyoffice",
                    wave_introduced: 10,
                    summary: "Execute EasyOffice selective-layer integration readiness audit across real Apple IWA schema, BID128, .iwpv2 HMAC, and safety budgets",
                },
            ],
        }
    }
}

/// Represents `WorkCapsule` (work capsule) in `manifest`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkCapsule {
    pub format_kind: ContainerFormatKind,
    pub input_bytes: usize,
    pub fingerprint_fnv1a64: u64,
    pub budget: SecurityBudget,
    pub total_members: usize,
    pub decrypted_members: usize,
    pub pruned_encrypted_members: usize,
    pub password_hint: Option<String>,
    pub pbkdf2_iterations: Option<u32>,
}

impl WorkCapsule {
    /// Creates a new `WorkCapsule` instance.
    pub fn new(format_kind: ContainerFormatKind, raw: &[u8], budget: SecurityBudget) -> Self {
        Self {
            format_kind,
            input_bytes: raw.len(),
            fingerprint_fnv1a64: fnv1a64_fingerprint(raw),
            budget,
            total_members: 0,
            decrypted_members: 0,
            pruned_encrypted_members: 0,
            password_hint: None,
            pbkdf2_iterations: None,
        }
    }
}

/// Computes or performs `fnv1a64_fingerprint` in `manifest`.
#[inline]
pub fn fnv1a64_fingerprint(data: &[u8]) -> u64 {
    let mut h: u64 = 0xCBF2_9CE4_8422_2325;
    for &b in data {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01B3);
    }
    h
}
