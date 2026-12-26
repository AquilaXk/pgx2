#![forbid(unsafe_code)]

//! Structured actionable diagnostics (`Pgx2Diagnostic` / `PgxError`) and stage classifications.

use pgx2_container::ContainerError;
use pgx2_contracts::BudgetViolation;
#[cfg(feature = "crypto")]
use pgx2_crypto::CryptoError;
use pgx2_drawable::DrawableError;
use pgx2_edit::EditError;
#[cfg(feature = "equation")]
use pgx2_equation::EquationError;
#[cfg(feature = "layout")]
use pgx2_font::FontError;
use pgx2_image::ImageError;
#[cfg(feature = "interop")]
use pgx2_interop::InteropError;
#[cfg(feature = "legacy09")]
use pgx2_legacy09::Legacy09Error;
use pgx2_model::ModelError;
#[cfg(feature = "pdf")]
use pgx2_pdf::PdfError;
#[cfg(feature = "raster")]
use pgx2_raster::RasterError;
use pgx2_wire::WireError;
use std::fmt;

/// Error returned when selectively decrypting and querying a password-protected `.pages` archive.
#[cfg(feature = "crypto")]
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EncryptedQueryError {
    /// Cryptographic verification or AES/PBKDF2 decryption failure.
    Crypto(CryptoError),
    /// Container or document model decoding failure.
    Model(ModelError),
}

#[cfg(feature = "crypto")]
impl fmt::Display for EncryptedQueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EncryptedQueryError::Crypto(e) => write!(f, "encrypted query crypto error: {}", e),
            EncryptedQueryError::Model(e) => write!(f, "encrypted query model error: {}", e),
        }
    }
}

#[cfg(feature = "crypto")]
impl std::error::Error for EncryptedQueryError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            EncryptedQueryError::Crypto(e) => Some(e),
            EncryptedQueryError::Model(e) => Some(e),
        }
    }
}

/// Pipeline stage that originated a [`Pgx2Diagnostic`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticStage {
    Contracts,
    Crypto,
    Legacy09,
    Font,
    Image,
    Drawable,
    Container,
    Wire,
    Model,
    Edit,
    Layout,
    Chart,
    Equation,
    Raster,
    Pdf,
    Interop,
    Cancelled,
}

#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pgx2Diagnostic {
    pub code: &'static str,
    pub stage: DiagnosticStage,
    pub message: String,
    pub hint: &'static str,
    pub utf16_offset: Option<u32>,
}

impl fmt::Display for Pgx2Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "[{}] ({:?}) {} | hint: {}",
            self.code, self.stage, self.message, self.hint
        )
    }
}

impl std::error::Error for Pgx2Diagnostic {}

impl From<BudgetViolation> for Pgx2Diagnostic {
    fn from(b: BudgetViolation) -> Self {
        Self {
            code: b.code(),
            stage: DiagnosticStage::Contracts,
            message: b.to_string(),
            hint: "Raise SecurityBudget limits only for trusted local batch processing.",
            utf16_offset: None,
        }
    }
}

impl From<ImageError> for Pgx2Diagnostic {
    fn from(e: ImageError) -> Self {
        match e {
            ImageError::Budget(b) => Self::from(b),
            other => {
                let hint = match &other {
                    ImageError::UnrecognizedSignature => {
                        "Supply a valid PNG, JPEG, TIFF, GIF, or BMP media stream."
                    }
                    ImageError::ChecksumMismatch { .. } | ImageError::EntropyDecodeFault(_) => {
                        "Media asset entropy stream or CRC/Adler32 checksum is corrupted."
                    }
                    ImageError::InvalidDimensions { .. } => {
                        "Verify image pixel dimensions are non-zero and within SecurityBudget limits."
                    }
                    _ => "Inspect image headers via pgx2-cli inspect-image to diagnose codec framing.",
                };
                Self {
                    code: other.code(),
                    stage: DiagnosticStage::Image,
                    message: other.to_string(),
                    hint,
                    utf16_offset: None,
                }
            }
        }
    }
}

impl From<DrawableError> for Pgx2Diagnostic {
    fn from(e: DrawableError) -> Self {
        let (code, hint) = match &e {
            DrawableError::EmptyPath => (
                "PGX2-E751",
                "Ensure custom TSDrawable Bezier paths begin with at least one MoveTo command.",
            ),
            DrawableError::SyntaxError { .. } | DrawableError::InvalidNumericToken { .. } => (
                "PGX2-E752",
                "Validate W3C SVG path data commands (M, L, H, V, Q, T, C, S, A, Z) and numeric tokens.",
            ),
            DrawableError::InvalidDimensions => (
                "PGX2-E753",
                "Drawable bounding frame width and height must both be strictly positive.",
            ),
            DrawableError::MaxGroupDepthExceeded { .. } => (
                "PGX2-B011",
                "Flatten deeply nested TSD.GroupArchive hierarchies below SecurityBudget::max_drawable_group_depth.",
            ),
            DrawableError::WireDecode(_) => (
                "PGX2-E754",
                "Inspect TSDrawables IWA archive objects via pgx2-cli inspect-drawables.",
            ),
            DrawableError::MediaDecode(_) => (
                "PGX2-E755",
                "Verify the referenced Data/* media asset exists inside the .pages package.",
            ),
            _ => (
                "PGX2-E799",
                "Inspect TSDrawables geometry and media attributes.",
            ),
        };
        Self {
            code,
            stage: if code == "PGX2-B011" {
                DiagnosticStage::Contracts
            } else {
                DiagnosticStage::Drawable
            },
            message: e.to_string(),
            hint,
            utf16_offset: None,
        }
    }
}

#[cfg(feature = "layout")]
impl From<FontError> for Pgx2Diagnostic {
    fn from(e: FontError) -> Self {
        let (code, hint) = match &e {
            FontError::InvalidSfntSignature(_) | FontError::EmptyTtcCollection => (
                "PGX2-E601",
                "Provide a valid TrueType (.ttf), OpenType CFF (.otf), or TrueType Collection (.ttc) font.",
            ),
            FontError::FaceIndexOutOfBounds { .. } => (
                "PGX2-E602",
                "Inspect available face indices inside the .ttc collection via pgx2-cli inspect-font.",
            ),
            FontError::MissingRequiredTable(_) | FontError::CorruptTable { .. } => (
                "PGX2-E603",
                "Verify required SFNT tables (head, hhea, maxp, hmtx, cmap) are intact and pass checksum.",
            ),
            FontError::OutlineRecursionLimitExceeded(_) | FontError::CharStringFault(_) => (
                "PGX2-E604",
                "Font contains cyclic compound glyf components or malformed Type 2 CFF CharStrings.",
            ),
            FontError::BudgetExceeded(b) => return Self::from(b.clone()),
            _ => (
                "PGX2-E699",
                "Verify font file path permissions and SFNT binary integrity.",
            ),
        };
        Self {
            code,
            stage: DiagnosticStage::Font,
            message: e.to_string(),
            hint,
            utf16_offset: None,
        }
    }
}

#[cfg(feature = "crypto")]
impl From<CryptoError> for Pgx2Diagnostic {
    fn from(e: CryptoError) -> Self {
        let hint = match &e {
            CryptoError::EmptyPassword | CryptoError::InvalidPassword => {
                "Verify the .iwpv2 document password or inspect .iwph hint via Editor::inspect_bytes."
            }
            CryptoError::MissingVerifier => {
                "Archive is not password-protected; call Editor::open_bytes directly."
            }
            _ => "Ensure the .iwpv2 verifier (104B) and encrypted member AES-128-CBC envelopes are intact.",
        };
        Self {
            code: e.code(),
            stage: DiagnosticStage::Crypto,
            message: e.to_string(),
            hint,
            utf16_offset: None,
        }
    }
}

#[cfg(feature = "legacy09")]
impl From<Legacy09Error> for Pgx2Diagnostic {
    fn from(e: Legacy09Error) -> Self {
        match e {
            Legacy09Error::Container(c) => Self::from(c),
            Legacy09Error::Model(m) => Self::from(m),
            Legacy09Error::Budget(b) => Self::from(b),
            other => Self {
                code: other.code(),
                stage: DiagnosticStage::Legacy09,
                message: other.to_string(),
                hint: "Ensure legacy Pages '09 bundle contains a valid index.xml or RFC 1952 index.xml.gz.",
                utf16_offset: None,
            },
        }
    }
}

#[cfg(feature = "crypto")]
impl From<EncryptedQueryError> for Pgx2Diagnostic {
    fn from(e: EncryptedQueryError) -> Self {
        match e {
            EncryptedQueryError::Crypto(c) => Self::from(c),
            EncryptedQueryError::Model(m) => Self::from(m),
        }
    }
}

impl From<ContainerError> for Pgx2Diagnostic {
    fn from(e: ContainerError) -> Self {
        match e {
            ContainerError::Budget(b) => Self::from(b),
            ContainerError::MacOsAliasPlaceholder => Self {
                code: "PGX2-E101",
                stage: DiagnosticStage::Container,
                message: "Input file is an un-downloaded macOS Alias / iCloud placeholder".to_string(),
                hint: "Download the real .pages archive locally from iCloud Drive before opening.",
                utf16_offset: None,
            },
            ContainerError::EncryptedIwpv2 { pbkdf2_iterations } => Self {
                code: "PGX2-E102",
                stage: DiagnosticStage::Container,
                message: format!(
                    "Password-encrypted .pages (.iwpv2, PBKDF2 {} iterations)",
                    pbkdf2_iterations
                ),
                hint: "Call Editor::open_bytes_with_password(bytes, password) to decrypt and open.",
                utf16_offset: None,
            },
            ContainerError::LegacyIwork09Unsupported => Self {
                code: "PGX2-E103",
                stage: DiagnosticStage::Container,
                message: "Legacy '08/'09 XML .pages package detected".to_string(),
                hint: "Call Editor::open_bytes or pgx2_legacy09::open_pages09_zip_bytes to auto-migrate.",
                utf16_offset: None,
            },
            ContainerError::DeflateCorrupt { entry, detail } => Self {
                code: "PGX2-E104",
                stage: DiagnosticStage::Container,
                message: format!("Corrupt DEFLATE stream in entry '{}': {}", entry, detail),
                hint: "Re-archive or repair the damaged ZIP member before opening.",
                utf16_offset: None,
            },
            other => Self {
                code: "PGX2-E199",
                stage: DiagnosticStage::Container,
                message: other.to_string(),
                hint: "Verify the .pages archive is an intact STORED/DEFLATE ZIP or package bundle.",
                utf16_offset: None,
            },
        }
    }
}

impl From<WireError> for Pgx2Diagnostic {
    fn from(e: WireError) -> Self {
        Self {
            code: "PGX2-E201",
            stage: DiagnosticStage::Wire,
            message: e.to_string(),
            hint:
                "Check IWA Snappy chunk framing (0x00 + 24-bit LE length) and ArchiveInfo headers.",
            utf16_offset: None,
        }
    }
}

impl From<ModelError> for Pgx2Diagnostic {
    fn from(e: ModelError) -> Self {
        match e {
            ModelError::Container(c) => Self::from(c),
            ModelError::Wire(w) => Self::from(w),
            ModelError::Image(im) => Self::from(im),
            ModelError::Drawable(dr) => Self::from(dr),
            ModelError::Budget(b) => Self::from(b),
            ModelError::EquationSyntax(msg) => Self {
                code: "PGX2-E851",
                stage: DiagnosticStage::Equation,
                message: msg,
                hint: "Verify LaTeX brace balance, environment names, or W3C MathML 3 syntax.",
                utf16_offset: None,
            },
            ModelError::InvalidUtf16RunBounds {
                run_index,
                utf16_len,
            } => Self {
                code: "PGX2-E301",
                stage: DiagnosticStage::Model,
                message: format!(
                    "Attribute run character_index {} exceeds UTF-16 length {}",
                    run_index, utf16_len
                ),
                hint: "Compute all TSWP attribute run indices in UTF-16 code units, never UTF-8 bytes.",
                utf16_offset: Some(run_index),
            },
            other => Self {
                code: "PGX2-E399",
                stage: DiagnosticStage::Model,
                message: other.to_string(),
                hint: "Ensure Index/Document.iwa contains TP.DocumentArchive (type 10000) with field #15 super.",
                utf16_offset: None,
            },
        }
    }
}

impl From<EditError> for Pgx2Diagnostic {
    fn from(e: EditError) -> Self {
        match e {
            EditError::Model(m) => Self::from(m),
            EditError::InvalidUtf16Boundary(off) => Self {
                code: "PGX2-E401",
                stage: DiagnosticStage::Edit,
                message: format!("UTF-16 offset {} splits a surrogate pair", off),
                hint: "Use editor.session.utf_index().snap_utf16_floor(pos) to align cursor positions.",
                utf16_offset: Some(off),
            },
            EditError::ProtectedFootnoteInRange { anchor_utf16 } => Self {
                code: "PGX2-E402",
                stage: DiagnosticStage::Edit,
                message: format!(
                    "Refusing implicit deletion across footnote anchor at UTF-16 offset {}",
                    anchor_utf16
                ),
                hint: "Call session.delete_footnote_at(Utf16Offset(anchor)) to remove a footnote explicitly.",
                utf16_offset: Some(anchor_utf16),
            },
            other => Self {
                code: "PGX2-E499",
                stage: DiagnosticStage::Edit,
                message: other.to_string(),
                hint: "Ensure edit start offset is <= end offset and within document bounds.",
                utf16_offset: None,
            },
        }
    }
}

#[cfg(feature = "equation")]
impl From<EquationError> for Pgx2Diagnostic {
    fn from(e: EquationError) -> Self {
        match e {
            EquationError::Budget(b) => Self::from(b),
            other => Self {
                code: "PGX2-E851",
                stage: DiagnosticStage::Equation,
                message: other.to_string(),
                hint: "Verify LaTeX brace balance, environment names, or W3C MathML 3 syntax.",
                utf16_offset: None,
            },
        }
    }
}

#[cfg(feature = "raster")]
impl From<RasterError> for Pgx2Diagnostic {
    fn from(e: RasterError) -> Self {
        match e {
            RasterError::Budget(b) => Self::from(b),
            RasterError::Image(img) => Self::from(img),
            other => Self {
                code: "PGX2-E901",
                stage: DiagnosticStage::Raster,
                message: other.to_string(),
                hint: "Check page index bounds, target PPI (72/96/144/300), and SecurityBudget framebuffer limits.",
                utf16_offset: None,
            },
        }
    }
}

#[cfg(feature = "pdf")]
impl From<PdfError> for Pgx2Diagnostic {
    fn from(e: PdfError) -> Self {
        match e {
            PdfError::Budget(b) => Self::from(b),
            PdfError::Image(img) => Self::from(img),
            other => Self {
                code: "PGX2-E951",
                stage: DiagnosticStage::Pdf,
                message: other.to_string(),
                hint: "Verify PDF 1.7 xref structure, Flate stream compression, and page bounds.",
                utf16_offset: None,
            },
        }
    }
}

#[cfg(feature = "interop")]
impl From<InteropError> for Pgx2Diagnostic {
    fn from(e: InteropError) -> Self {
        match e {
            InteropError::Budget(b) => Self::from(b),
            InteropError::Container(c) => Self::from(c),
            InteropError::Model(m) => Self::from(m),
            InteropError::Equation(eq) => Self::from(eq),
            InteropError::Image(im) => Self::from(im),
            other => Self {
                code: "PGX2-E971",
                stage: DiagnosticStage::Interop,
                message: other.to_string(),
                hint: "Verify DOCX OPC relationships, HTML5/XHTML well-formedness, or EPUB 3.3 OCF mimetype header.",
                utf16_offset: None,
            },
        }
    }
}
