#![forbid(unsafe_code)]

//! Safe handle-table C-ABI FFI surface and generated `pgx2.h` C11 header definitions.
//!
//! All state crossing the host boundary is addressed through opaque 64-bit generational
//! handles (`(generation << 32) | slot_index`) stored in a `Send + Sync` arena registry.
//! Because no raw pointers are dereferenced across the boundary, the crate compiles under
//! `#![forbid(unsafe_code)]` with zero `unsafe` blocks while exposing `extern "C"` entrypoints
//! for host embeddings and optional thin C wrapper shims.

use pgx2::{CancelToken, Dpi, Editor, Pgx2Diagnostic, Utf16Offset};
use pgx2_contracts::{EngineCapabilityManifest, SecurityBudget};
use pgx2_query::BlockMaxWandCorpusIndex;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{OnceLock, RwLock};

/// Frozen `v2.0.0` C-ABI protocol version constant (`0x0200_0000`).
pub const PGX2_ABI_VERSION_HEX: u32 = 0x0200_0000;

/// Permanently invalid null handle sentinel.
pub const PGX2_NULL_HANDLE: u64 = 0;

/// Default upper bound on simultaneously live handles in a single `FfiHandleArena`.
pub const DEFAULT_MAX_LIVE_HANDLES: usize = 16_384;

/// Maximum byte length allowed for a single staged C-ABI byte buffer (`64 MiB`).
pub const MAX_STAGED_BUFFER_BYTES: usize = 64 * 1024 * 1024;

/// Opaque 64-bit generational handle (`high 32 bits = generation`, `low 32 bits = slot_index`).
#[repr(transparent)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FfiHandle(pub u64);

impl FfiHandle {
    /// Packs a 32-bit slot index and non-zero 32-bit generation counter into a 64-bit handle.
    #[inline]
    pub const fn pack(slot_index: u32, generation: u32) -> Self {
        Self(((generation as u64) << 32) | (slot_index as u64))
    }

    /// Extracts the low 32-bit arena slot index.
    #[inline]
    pub const fn slot_index(self) -> u32 {
        (self.0 & 0xFFFF_FFFF) as u32
    }

    /// Extracts the high 32-bit generation counter used to detect stale ABA reuse.
    #[inline]
    pub const fn generation(self) -> u32 {
        (self.0 >> 32) as u32
    }

    /// Returns `true` when the handle is `PGX2_NULL_HANDLE` or carries a zero generation.
    #[inline]
    pub const fn is_null(self) -> bool {
        self.0 == PGX2_NULL_HANDLE || self.generation() == 0
    }
}

/// Stable status codes returned across the zero-unsafe handle boundary.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Pgx2StatusCode {
    /// Operation succeeded.
    Ok = 0,
    /// Caller passed `PGX2_NULL_HANDLE`, an unknown arena ID, or an out-of-range slot.
    NullOrInvalidHandle = 1,
    /// Handle generation does not match the current slot generation (use-after-release).
    StaleGeneration = 2,
    /// Handle refers to a live resource of an incompatible kind (e.g. buffer instead of document).
    WrongResourceKind = 3,
    /// Input exceeded a `SecurityBudget` fail-closed bound.
    BudgetViolation = 4,
    /// Password verification or authenticated decryption check failed.
    CryptoIntegrityFault = 5,
    /// Operation aborted via a cooperative `CancelToken`.
    Cancelled = 6,
    /// Document parsing, layout, editing, or export returned a structured diagnostic.
    DiagnosticError = 7,
    /// Arena reached its configured live handle capacity limit.
    ArenaCapacityExceeded = 8,
}

impl Pgx2StatusCode {
    /// Maps a structured `Pgx2Diagnostic` code prefix into a stable `Pgx2StatusCode`.
    pub fn from_diagnostic(diag: &Pgx2Diagnostic) -> Self {
        if diag.code == "PGX2-B099" {
            Self::Cancelled
        } else if diag.code.starts_with("PGX2-B") {
            Self::BudgetViolation
        } else if diag.code.starts_with("PGX2-C") {
            Self::CryptoIntegrityFault
        } else {
            Self::DiagnosticError
        }
    }
}

enum FfiResource {
    Document(Box<Editor>),
    ByteBuffer(Vec<u8>),
    CorpusIndex(BlockMaxWandCorpusIndex),
}

struct ArenaSlot {
    generation: u32,
    resource: Option<FfiResource>,
}

struct ArenaInner {
    slots: Vec<ArenaSlot>,
    free_list: Vec<u32>,
    live_count: usize,
    max_live_handles: usize,
    last_status: Pgx2StatusCode,
    last_diagnostic: Option<Pgx2Diagnostic>,
}

impl ArenaInner {
    fn record_err(&mut self, diag: Pgx2Diagnostic) -> Pgx2StatusCode {
        let status = Pgx2StatusCode::from_diagnostic(&diag);
        self.last_status = status;
        self.last_diagnostic = Some(diag);
        status
    }

    fn record_status(&mut self, status: Pgx2StatusCode) -> Pgx2StatusCode {
        self.last_status = status;
        status
    }

    fn alloc(&mut self, res: FfiResource) -> Result<FfiHandle, Pgx2StatusCode> {
        if self.live_count >= self.max_live_handles {
            self.last_status = Pgx2StatusCode::ArenaCapacityExceeded;
            return Err(Pgx2StatusCode::ArenaCapacityExceeded);
        }
        if let Some(slot_idx) = self.free_list.pop() {
            let slot = &mut self.slots[slot_idx as usize];
            slot.resource = Some(res);
            self.live_count += 1;
            self.last_status = Pgx2StatusCode::Ok;
            return Ok(FfiHandle::pack(slot_idx, slot.generation));
        }
        let Ok(slot_idx) = u32::try_from(self.slots.len()) else {
            self.last_status = Pgx2StatusCode::ArenaCapacityExceeded;
            return Err(Pgx2StatusCode::ArenaCapacityExceeded);
        };
        let generation = 1u32;
        self.slots.push(ArenaSlot {
            generation,
            resource: Some(res),
        });
        self.live_count += 1;
        self.last_status = Pgx2StatusCode::Ok;
        Ok(FfiHandle::pack(slot_idx, generation))
    }

    fn resolve_mut(&mut self, h: FfiHandle) -> Result<&mut FfiResource, Pgx2StatusCode> {
        if h.is_null() {
            return Err(Pgx2StatusCode::NullOrInvalidHandle);
        }
        let idx = h.slot_index() as usize;
        let Some(slot) = self.slots.get_mut(idx) else {
            return Err(Pgx2StatusCode::NullOrInvalidHandle);
        };
        if slot.generation != h.generation() || slot.resource.is_none() {
            return Err(Pgx2StatusCode::StaleGeneration);
        }
        slot.resource
            .as_mut()
            .ok_or(Pgx2StatusCode::StaleGeneration)
    }

    fn resolve_ref(&self, h: FfiHandle) -> Result<&FfiResource, Pgx2StatusCode> {
        if h.is_null() {
            return Err(Pgx2StatusCode::NullOrInvalidHandle);
        }
        let idx = h.slot_index() as usize;
        let Some(slot) = self.slots.get(idx) else {
            return Err(Pgx2StatusCode::NullOrInvalidHandle);
        };
        if slot.generation != h.generation() || slot.resource.is_none() {
            return Err(Pgx2StatusCode::StaleGeneration);
        }
        slot.resource
            .as_ref()
            .ok_or(Pgx2StatusCode::StaleGeneration)
    }

    fn release(&mut self, h: FfiHandle) -> Pgx2StatusCode {
        if h.is_null() {
            return self.record_status(Pgx2StatusCode::NullOrInvalidHandle);
        }
        let idx = h.slot_index() as usize;
        let Some(slot) = self.slots.get_mut(idx) else {
            return self.record_status(Pgx2StatusCode::NullOrInvalidHandle);
        };
        if slot.generation != h.generation() || slot.resource.is_none() {
            return self.record_status(Pgx2StatusCode::StaleGeneration);
        }
        slot.resource = None;
        let next_gen = slot.generation.wrapping_add(1);
        slot.generation = if next_gen == 0 { 1 } else { next_gen };
        self.free_list.push(h.slot_index());
        self.live_count = self.live_count.saturating_sub(1);
        self.record_status(Pgx2StatusCode::Ok)
    }
}

/// Thread-safe (`Send + Sync`) zero-`unsafe` generational handle table for host language bindings.
pub struct FfiHandleArena {
    inner: RwLock<ArenaInner>,
}

impl Default for FfiHandleArena {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_LIVE_HANDLES)
    }
}

impl FfiHandleArena {
    /// Creates an isolated handle arena bounded to `max_live_handles` concurrent slots.
    pub fn new(max_live_handles: usize) -> Self {
        Self {
            inner: RwLock::new(ArenaInner {
                slots: Vec::with_capacity(64),
                free_list: Vec::new(),
                live_count: 0,
                max_live_handles: max_live_handles.max(1),
                last_status: Pgx2StatusCode::Ok,
                last_diagnostic: None,
            }),
        }
    }

    /// Returns the frozen C-ABI protocol version constant (`PGX2_ABI_VERSION_HEX`).
    pub const fn abi_version_hex(&self) -> u32 {
        PGX2_ABI_VERSION_HEX
    }

    /// Returns the number of currently live handles allocated in this arena.
    pub fn live_handle_count(&self) -> usize {
        self.inner.read().map(|g| g.live_count).unwrap_or(0)
    }

    /// Returns the most recent status code recorded by mutating operations on this arena.
    pub fn last_status(&self) -> Pgx2StatusCode {
        self.inner
            .read()
            .map(|g| g.last_status)
            .unwrap_or(Pgx2StatusCode::DiagnosticError)
    }

    /// Returns `true` if `h` currently resolves to a live resource with a matching generation.
    pub fn contains_valid_handle(&self, h: FfiHandle) -> bool {
        self.inner
            .read()
            .map(|g| g.resolve_ref(h).is_ok())
            .unwrap_or(false)
    }

    /// Serializes the last recorded diagnostic into a compact JSON string.
    pub fn last_diagnostic_json(&self) -> String {
        let Ok(guard) = self.inner.read() else {
            return "{\"code\":\"PGX2-LOCK\",\"message\":\"poisoned arena lock\"}".to_string();
        };
        match &guard.last_diagnostic {
            Some(d) => format!(
                "{{\"code\":\"{}\",\"stage\":\"{:?}\",\"message\":\"{}\"}}",
                d.code,
                d.stage,
                d.message.replace('\\', "\\\\").replace('"', "\\\"")
            ),
            None => "{\"code\":\"OK\",\"stage\":\"None\",\"message\":\"\"}".to_string(),
        }
    }

    /// Allocates an empty byte buffer handle for safe C-ABI word-staged transfers.
    pub fn create_byte_buffer(&self) -> Result<FfiHandle, Pgx2StatusCode> {
        let mut g = self
            .inner
            .write()
            .map_err(|_| Pgx2StatusCode::DiagnosticError)?;
        g.alloc(FfiResource::ByteBuffer(Vec::new()))
    }

    /// Appends up to 8 little-endian bytes from `word` into a live byte buffer handle.
    pub fn push_byte_buffer_u64(
        &self,
        buf_h: FfiHandle,
        word: u64,
        valid_bytes: u32,
    ) -> Pgx2StatusCode {
        let count = valid_bytes as usize;
        if count == 0 || count > 8 {
            return Pgx2StatusCode::BudgetViolation;
        }
        let Ok(mut g) = self.inner.write() else {
            return Pgx2StatusCode::DiagnosticError;
        };
        let status = match g.resolve_mut(buf_h) {
            Ok(FfiResource::ByteBuffer(buf)) => {
                if buf.len().saturating_add(count) > MAX_STAGED_BUFFER_BYTES {
                    Pgx2StatusCode::BudgetViolation
                } else {
                    let le = word.to_le_bytes();
                    buf.extend_from_slice(&le[..count]);
                    Pgx2StatusCode::Ok
                }
            }
            Ok(_) => Pgx2StatusCode::WrongResourceKind,
            Err(code) => code,
        };
        g.record_status(status)
    }

    /// Returns the byte length of a live byte buffer handle, or `0` if invalid.
    pub fn byte_buffer_len(&self, buf_h: FfiHandle) -> Result<usize, Pgx2StatusCode> {
        let g = self
            .inner
            .read()
            .map_err(|_| Pgx2StatusCode::DiagnosticError)?;
        match g.resolve_ref(buf_h)? {
            FfiResource::ByteBuffer(b) => Ok(b.len()),
            _ => Err(Pgx2StatusCode::WrongResourceKind),
        }
    }

    /// Reads up to 8 little-endian bytes starting at `byte_offset` from a live byte buffer handle.
    pub fn read_byte_buffer_u64(
        &self,
        buf_h: FfiHandle,
        byte_offset: usize,
    ) -> Result<u64, Pgx2StatusCode> {
        let g = self
            .inner
            .read()
            .map_err(|_| Pgx2StatusCode::DiagnosticError)?;
        match g.resolve_ref(buf_h)? {
            FfiResource::ByteBuffer(b) => {
                let mut chunk = [0u8; 8];
                if byte_offset < b.len() {
                    let avail = (b.len() - byte_offset).min(8);
                    chunk[..avail].copy_from_slice(&b[byte_offset..byte_offset + avail]);
                }
                Ok(u64::from_le_bytes(chunk))
            }
            _ => Err(Pgx2StatusCode::WrongResourceKind),
        }
    }

    /// Opens an in-memory `.pages` archive under `budget` and optional `cancel` token.
    pub fn open_document_bytes(
        &self,
        bytes: &[u8],
        budget: &SecurityBudget,
        cancel: Option<&CancelToken>,
    ) -> Result<FfiHandle, Pgx2StatusCode> {
        if budget.validate().is_err() {
            return Err(Pgx2StatusCode::BudgetViolation);
        }
        let editor = match Editor::open_bytes_with_budget_and_cancel(bytes, budget, cancel) {
            Ok(ed) => ed,
            Err(diag) => {
                let mut g = self
                    .inner
                    .write()
                    .map_err(|_| Pgx2StatusCode::DiagnosticError)?;
                return Err(g.record_err(diag));
            }
        };
        let mut g = self
            .inner
            .write()
            .map_err(|_| Pgx2StatusCode::DiagnosticError)?;
        g.alloc(FfiResource::Document(Box::new(editor)))
    }

    /// Opens a password-protected `.iwpv2` `.pages` archive using `password`.
    pub fn open_encrypted_document_bytes(
        &self,
        bytes: &[u8],
        password: &str,
    ) -> Result<FfiHandle, Pgx2StatusCode> {
        let editor = match Editor::open_bytes_with_password(bytes, password) {
            Ok(ed) => ed,
            Err(diag) => {
                let mut g = self
                    .inner
                    .write()
                    .map_err(|_| Pgx2StatusCode::DiagnosticError)?;
                return Err(g.record_err(diag));
            }
        };
        let mut g = self
            .inner
            .write()
            .map_err(|_| Pgx2StatusCode::DiagnosticError)?;
        g.alloc(FfiResource::Document(Box::new(editor)))
    }

    /// Allocates an empty Block-Max WAND full-text corpus index handle.
    pub fn create_corpus_index(&self) -> Result<FfiHandle, Pgx2StatusCode> {
        let mut g = self
            .inner
            .write()
            .map_err(|_| Pgx2StatusCode::DiagnosticError)?;
        g.alloc(FfiResource::CorpusIndex(BlockMaxWandCorpusIndex::new()))
    }

    /// Indexes a text document into a live `CorpusIndex` handle under `budget`.
    pub fn index_document_into_corpus(
        &self,
        corpus_h: FfiHandle,
        doc_key: &str,
        title: &str,
        body: &str,
        budget: &SecurityBudget,
    ) -> Pgx2StatusCode {
        if budget.validate().is_err() {
            return Pgx2StatusCode::BudgetViolation;
        }
        let Ok(mut g) = self.inner.write() else {
            return Pgx2StatusCode::DiagnosticError;
        };
        let res = match g.resolve_mut(corpus_h) {
            Ok(FfiResource::CorpusIndex(idx)) => {
                idx.index_text_document(doc_key, title, body, budget)
            }
            Ok(_) => return g.record_status(Pgx2StatusCode::WrongResourceKind),
            Err(code) => return g.record_status(code),
        };
        match res {
            Ok(_) => g.record_status(Pgx2StatusCode::Ok),
            Err(bv) => g.record_err(Pgx2Diagnostic::from(bv)),
        }
    }

    /// Replaces UTF-16 range `[start_u16, end_u16)` in a live document with `replacement`.
    pub fn replace_text_utf16(
        &self,
        doc_h: FfiHandle,
        start_u16: u32,
        end_u16: u32,
        replacement: &str,
    ) -> Pgx2StatusCode {
        let Ok(mut g) = self.inner.write() else {
            return Pgx2StatusCode::DiagnosticError;
        };
        let res = match g.resolve_mut(doc_h) {
            Ok(FfiResource::Document(ed)) => ed.session_mut().replace_text_utf16(
                Utf16Offset(start_u16),
                Utf16Offset(end_u16),
                replacement,
                "ffi_replace",
            ),
            Ok(_) => return g.record_status(Pgx2StatusCode::WrongResourceKind),
            Err(code) => return g.record_status(code),
        };
        match res {
            Ok(()) => g.record_status(Pgx2StatusCode::Ok),
            Err(e) => g.record_err(Pgx2Diagnostic::from(e)),
        }
    }

    /// Reverts the most recent edit transaction on `doc_h`.
    pub fn undo(&self, doc_h: FfiHandle) -> Pgx2StatusCode {
        let Ok(mut g) = self.inner.write() else {
            return Pgx2StatusCode::DiagnosticError;
        };
        let res = match g.resolve_mut(doc_h) {
            Ok(FfiResource::Document(ed)) => ed.undo(),
            Ok(_) => return g.record_status(Pgx2StatusCode::WrongResourceKind),
            Err(code) => return g.record_status(code),
        };
        match res {
            Ok(_) => g.record_status(Pgx2StatusCode::Ok),
            Err(d) => g.record_err(d),
        }
    }

    /// Reapplies the most recently undone edit transaction on `doc_h`.
    pub fn redo(&self, doc_h: FfiHandle) -> Pgx2StatusCode {
        let Ok(mut g) = self.inner.write() else {
            return Pgx2StatusCode::DiagnosticError;
        };
        let res = match g.resolve_mut(doc_h) {
            Ok(FfiResource::Document(ed)) => ed.redo(),
            Ok(_) => return g.record_status(Pgx2StatusCode::WrongResourceKind),
            Err(code) => return g.record_status(code),
        };
        match res {
            Ok(_) => g.record_status(Pgx2StatusCode::Ok),
            Err(d) => g.record_err(d),
        }
    }

    /// Captures the document's current UTF-8 body text into a new byte buffer handle.
    pub fn snapshot_text_buffer(&self, doc_h: FfiHandle) -> Result<FfiHandle, Pgx2StatusCode> {
        let mut g = self
            .inner
            .write()
            .map_err(|_| Pgx2StatusCode::DiagnosticError)?;
        let bytes = match g.resolve_ref(doc_h) {
            Ok(FfiResource::Document(ed)) => ed.session().snapshot().text.as_bytes().to_vec(),
            Ok(_) => return Err(g.record_status(Pgx2StatusCode::WrongResourceKind)),
            Err(code) => return Err(g.record_status(code)),
        };
        g.alloc(FfiResource::ByteBuffer(bytes))
    }

    /// Serializes `doc_h` to a `.pages` ZIP archive stored in a new byte buffer handle.
    pub fn save_pages_buffer(&self, doc_h: FfiHandle) -> Result<FfiHandle, Pgx2StatusCode> {
        let mut g = self
            .inner
            .write()
            .map_err(|_| Pgx2StatusCode::DiagnosticError)?;
        let res = match g.resolve_ref(doc_h) {
            Ok(FfiResource::Document(ed)) => ed.save_pages_bytes(),
            Ok(_) => return Err(g.record_status(Pgx2StatusCode::WrongResourceKind)),
            Err(code) => return Err(g.record_status(code)),
        };
        match res {
            Ok(bytes) => g.alloc(FfiResource::ByteBuffer(bytes)),
            Err(d) => Err(g.record_err(d)),
        }
    }

    /// Exports `doc_h` to ISO 32000-1 PDF 1.7 stored in a new byte buffer handle.
    pub fn export_pdf_buffer(
        &self,
        doc_h: FfiHandle,
        title: Option<&str>,
    ) -> Result<FfiHandle, Pgx2StatusCode> {
        let mut g = self
            .inner
            .write()
            .map_err(|_| Pgx2StatusCode::DiagnosticError)?;
        let res = match g.resolve_mut(doc_h) {
            Ok(FfiResource::Document(ed)) => ed.export_pdf_bytes(title).map(|(b, _, _)| b),
            Ok(_) => return Err(g.record_status(Pgx2StatusCode::WrongResourceKind)),
            Err(code) => return Err(g.record_status(code)),
        };
        match res {
            Ok(bytes) => g.alloc(FfiResource::ByteBuffer(bytes)),
            Err(d) => Err(g.record_err(d)),
        }
    }

    /// Exports `doc_h` to OOXML `.docx` stored in a new byte buffer handle.
    pub fn export_docx_buffer(
        &self,
        doc_h: FfiHandle,
        title: Option<&str>,
    ) -> Result<FfiHandle, Pgx2StatusCode> {
        let mut g = self
            .inner
            .write()
            .map_err(|_| Pgx2StatusCode::DiagnosticError)?;
        let res = match g.resolve_mut(doc_h) {
            Ok(FfiResource::Document(ed)) => ed.export_docx_bytes(title).map(|(b, _)| b),
            Ok(_) => return Err(g.record_status(Pgx2StatusCode::WrongResourceKind)),
            Err(code) => return Err(g.record_status(code)),
        };
        match res {
            Ok(bytes) => g.alloc(FfiResource::ByteBuffer(bytes)),
            Err(d) => Err(g.record_err(d)),
        }
    }

    /// Exports `doc_h` to semantic HTML5 stored in a new byte buffer handle.
    pub fn export_html5_buffer(
        &self,
        doc_h: FfiHandle,
        title: Option<&str>,
    ) -> Result<FfiHandle, Pgx2StatusCode> {
        let mut g = self
            .inner
            .write()
            .map_err(|_| Pgx2StatusCode::DiagnosticError)?;
        let res = match g.resolve_mut(doc_h) {
            Ok(FfiResource::Document(ed)) => ed.export_html5(title).map(|(h, _)| h.into_bytes()),
            Ok(_) => return Err(g.record_status(Pgx2StatusCode::WrongResourceKind)),
            Err(code) => return Err(g.record_status(code)),
        };
        match res {
            Ok(bytes) => g.alloc(FfiResource::ByteBuffer(bytes)),
            Err(d) => Err(g.record_err(d)),
        }
    }

    /// Exports `doc_h` to EPUB 3.3 stored in a new byte buffer handle.
    pub fn export_epub3_buffer(
        &self,
        doc_h: FfiHandle,
        title: Option<&str>,
    ) -> Result<FfiHandle, Pgx2StatusCode> {
        let mut g = self
            .inner
            .write()
            .map_err(|_| Pgx2StatusCode::DiagnosticError)?;
        let res = match g.resolve_mut(doc_h) {
            Ok(FfiResource::Document(ed)) => ed.export_epub3_bytes(title).map(|(b, _)| b),
            Ok(_) => return Err(g.record_status(Pgx2StatusCode::WrongResourceKind)),
            Err(code) => return Err(g.record_status(code)),
        };
        match res {
            Ok(bytes) => g.alloc(FfiResource::ByteBuffer(bytes)),
            Err(d) => Err(g.record_err(d)),
        }
    }

    /// Rasterizes `page_index` of `doc_h` at `dpi` into a PNG byte buffer handle.
    pub fn render_page_png_buffer(
        &self,
        doc_h: FfiHandle,
        page_index: usize,
        dpi: Dpi,
    ) -> Result<FfiHandle, Pgx2StatusCode> {
        let mut g = self
            .inner
            .write()
            .map_err(|_| Pgx2StatusCode::DiagnosticError)?;
        let res = match g.resolve_mut(doc_h) {
            Ok(FfiResource::Document(ed)) => {
                ed.render_page_png_bytes(page_index, dpi).map(|(b, _)| b)
            }
            Ok(_) => return Err(g.record_status(Pgx2StatusCode::WrongResourceKind)),
            Err(code) => return Err(g.record_status(code)),
        };
        match res {
            Ok(bytes) => g.alloc(FfiResource::ByteBuffer(bytes)),
            Err(d) => Err(g.record_err(d)),
        }
    }

    /// Copies the bytes stored in a live `ByteBuffer` handle.
    pub fn read_byte_buffer(&self, buf_h: FfiHandle) -> Result<Vec<u8>, Pgx2StatusCode> {
        let g = self
            .inner
            .read()
            .map_err(|_| Pgx2StatusCode::DiagnosticError)?;
        match g.resolve_ref(buf_h)? {
            FfiResource::ByteBuffer(b) => Ok(b.clone()),
            _ => Err(Pgx2StatusCode::WrongResourceKind),
        }
    }

    /// Releases a live handle, advancing its slot generation to prevent ABA reuse.
    pub fn release_handle(&self, h: FfiHandle) -> Pgx2StatusCode {
        let Ok(mut g) = self.inner.write() else {
            return Pgx2StatusCode::DiagnosticError;
        };
        g.release(h)
    }
}

static GLOBAL_ARENAS: OnceLock<RwLock<BTreeMap<u64, FfiHandleArena>>> = OnceLock::new();
static NEXT_ARENA_ID: AtomicU64 = AtomicU64::new(1);

fn arena_registry() -> &'static RwLock<BTreeMap<u64, FfiHandleArena>> {
    GLOBAL_ARENAS.get_or_init(|| RwLock::new(BTreeMap::new()))
}

fn with_arena<R>(arena_id: u64, f: impl FnOnce(&FfiHandleArena) -> R) -> Option<R> {
    let reg = arena_registry().read().ok()?;
    let arena = reg.get(&arena_id)?;
    Some(f(arena))
}

/// Returns the frozen C-ABI protocol version (`PGX2_ABI_VERSION_HEX`).
pub extern "C" fn pgx2_abi_version() -> u32 {
    PGX2_ABI_VERSION_HEX
}

/// Creates a new handle arena in the global registry and returns its non-zero `arena_id`.
pub extern "C" fn pgx2_arena_create(max_live_handles: usize) -> u64 {
    let cap = if max_live_handles == 0 {
        DEFAULT_MAX_LIVE_HANDLES
    } else {
        max_live_handles
    };
    let id = NEXT_ARENA_ID.fetch_add(1, Ordering::Relaxed);
    let Ok(mut reg) = arena_registry().write() else {
        return PGX2_NULL_HANDLE;
    };
    reg.insert(id, FfiHandleArena::new(cap));
    id
}

/// Destroys a previously created arena and frees all handles contained inside it.
pub extern "C" fn pgx2_arena_destroy(arena_id: u64) -> Pgx2StatusCode {
    let Ok(mut reg) = arena_registry().write() else {
        return Pgx2StatusCode::DiagnosticError;
    };
    if reg.remove(&arena_id).is_some() {
        Pgx2StatusCode::Ok
    } else {
        Pgx2StatusCode::NullOrInvalidHandle
    }
}

/// Returns the number of live handles in `arena_id`, or `0` if `arena_id` is invalid.
pub extern "C" fn pgx2_arena_live_count(arena_id: u64) -> usize {
    with_arena(arena_id, |a| a.live_handle_count()).unwrap_or(0)
}

/// Returns the last status code recorded on `arena_id`.
pub extern "C" fn pgx2_arena_last_status(arena_id: u64) -> Pgx2StatusCode {
    with_arena(arena_id, |a| a.last_status()).unwrap_or(Pgx2StatusCode::NullOrInvalidHandle)
}

/// Allocates a new empty byte buffer handle in `arena_id` for safe C-ABI staging.
pub extern "C" fn pgx2_buf_create(arena_id: u64) -> u64 {
    with_arena(arena_id, |a| {
        a.create_byte_buffer()
            .map(|h| h.0)
            .unwrap_or(PGX2_NULL_HANDLE)
    })
    .unwrap_or(PGX2_NULL_HANDLE)
}

/// Appends `valid_bytes` (`1..=8`) from little-endian `word` into a staged byte buffer handle.
pub extern "C" fn pgx2_buf_push_u64(
    arena_id: u64,
    buf: u64,
    word: u64,
    valid_bytes: u32,
) -> Pgx2StatusCode {
    with_arena(arena_id, |a| {
        a.push_byte_buffer_u64(FfiHandle(buf), word, valid_bytes)
    })
    .unwrap_or(Pgx2StatusCode::NullOrInvalidHandle)
}

/// Returns the byte length of a live byte buffer handle, or `0` on invalid handle.
pub extern "C" fn pgx2_buf_len(arena_id: u64, buf: u64) -> usize {
    with_arena(arena_id, |a| a.byte_buffer_len(FfiHandle(buf)).unwrap_or(0)).unwrap_or(0)
}

/// Reads up to 8 little-endian bytes starting at `byte_offset` from a live byte buffer handle.
pub extern "C" fn pgx2_buf_read_u64(arena_id: u64, buf: u64, byte_offset: usize) -> u64 {
    with_arena(arena_id, |a| {
        a.read_byte_buffer_u64(FfiHandle(buf), byte_offset)
            .unwrap_or(0)
    })
    .unwrap_or(0)
}

/// Opens a `.pages` document whose bytes were staged in `buf`, returning a document handle or `0`.
pub extern "C" fn pgx2_doc_open_buffer(arena_id: u64, buf: u64) -> u64 {
    with_arena(arena_id, |a| {
        let Ok(raw) = a.read_byte_buffer(FfiHandle(buf)) else {
            return PGX2_NULL_HANDLE;
        };
        a.open_document_bytes(&raw, &SecurityBudget::strict_default(), None)
            .map(|h| h.0)
            .unwrap_or(PGX2_NULL_HANDLE)
    })
    .unwrap_or(PGX2_NULL_HANDLE)
}

/// Replaces UTF-16 range `[start_u16, end_u16)` using UTF-8 bytes staged in `utf8_buf`.
pub extern "C" fn pgx2_doc_replace_utf16_buffer(
    arena_id: u64,
    doc: u64,
    start_u16: u32,
    end_u16: u32,
    utf8_buf: u64,
) -> Pgx2StatusCode {
    with_arena(arena_id, |a| {
        let raw = match a.read_byte_buffer(FfiHandle(utf8_buf)) {
            Ok(b) => b,
            Err(code) => return code,
        };
        let Ok(text) = std::str::from_utf8(&raw) else {
            return Pgx2StatusCode::DiagnosticError;
        };
        a.replace_text_utf16(FfiHandle(doc), start_u16, end_u16, text)
    })
    .unwrap_or(Pgx2StatusCode::NullOrInvalidHandle)
}

/// Reverts the last edit transaction on `doc` inside `arena_id`.
pub extern "C" fn pgx2_doc_undo(arena_id: u64, doc: u64) -> Pgx2StatusCode {
    with_arena(arena_id, |a| a.undo(FfiHandle(doc))).unwrap_or(Pgx2StatusCode::NullOrInvalidHandle)
}

/// Reapplies the last undone edit transaction on `doc` inside `arena_id`.
pub extern "C" fn pgx2_doc_redo(arena_id: u64, doc: u64) -> Pgx2StatusCode {
    with_arena(arena_id, |a| a.redo(FfiHandle(doc))).unwrap_or(Pgx2StatusCode::NullOrInvalidHandle)
}

/// Snapshots `doc` body text into a new byte buffer handle, returning `0` on error.
pub extern "C" fn pgx2_doc_snapshot_text(arena_id: u64, doc: u64) -> u64 {
    with_arena(arena_id, |a| {
        a.snapshot_text_buffer(FfiHandle(doc))
            .map(|h| h.0)
            .unwrap_or(PGX2_NULL_HANDLE)
    })
    .unwrap_or(PGX2_NULL_HANDLE)
}

/// Serializes `doc` to `.pages` bytes in a new byte buffer handle, returning `0` on error.
pub extern "C" fn pgx2_doc_save_pages(arena_id: u64, doc: u64) -> u64 {
    with_arena(arena_id, |a| {
        a.save_pages_buffer(FfiHandle(doc))
            .map(|h| h.0)
            .unwrap_or(PGX2_NULL_HANDLE)
    })
    .unwrap_or(PGX2_NULL_HANDLE)
}

/// Exports `doc` to PDF 1.7 bytes in a new byte buffer handle, returning `0` on error.
pub extern "C" fn pgx2_doc_export_pdf(arena_id: u64, doc: u64) -> u64 {
    with_arena(arena_id, |a| {
        a.export_pdf_buffer(FfiHandle(doc), None)
            .map(|h| h.0)
            .unwrap_or(PGX2_NULL_HANDLE)
    })
    .unwrap_or(PGX2_NULL_HANDLE)
}

/// Exports `doc` to OOXML `.docx` bytes in a new byte buffer handle, returning `0` on error.
pub extern "C" fn pgx2_doc_export_docx(arena_id: u64, doc: u64) -> u64 {
    with_arena(arena_id, |a| {
        a.export_docx_buffer(FfiHandle(doc), None)
            .map(|h| h.0)
            .unwrap_or(PGX2_NULL_HANDLE)
    })
    .unwrap_or(PGX2_NULL_HANDLE)
}

/// Exports `doc` to HTML5 bytes in a new byte buffer handle, returning `0` on error.
pub extern "C" fn pgx2_doc_export_html5(arena_id: u64, doc: u64) -> u64 {
    with_arena(arena_id, |a| {
        a.export_html5_buffer(FfiHandle(doc), None)
            .map(|h| h.0)
            .unwrap_or(PGX2_NULL_HANDLE)
    })
    .unwrap_or(PGX2_NULL_HANDLE)
}

/// Exports `doc` to EPUB 3.3 bytes in a new byte buffer handle, returning `0` on error.
pub extern "C" fn pgx2_doc_export_epub3(arena_id: u64, doc: u64) -> u64 {
    with_arena(arena_id, |a| {
        a.export_epub3_buffer(FfiHandle(doc), None)
            .map(|h| h.0)
            .unwrap_or(PGX2_NULL_HANDLE)
    })
    .unwrap_or(PGX2_NULL_HANDLE)
}

/// Rasterizes `page_index` of `doc` at `dpi` to PNG bytes in a new byte buffer handle.
pub extern "C" fn pgx2_doc_render_png(arena_id: u64, doc: u64, page_index: usize, dpi: u16) -> u64 {
    let resolved_dpi = match dpi {
        72 => Dpi::Points72,
        96 => Dpi::Css96,
        144 => Dpi::Retina144,
        300 => Dpi::Print300,
        other => Dpi::Custom(other.max(36)),
    };
    with_arena(arena_id, |a| {
        a.render_page_png_buffer(FfiHandle(doc), page_index, resolved_dpi)
            .map(|h| h.0)
            .unwrap_or(PGX2_NULL_HANDLE)
    })
    .unwrap_or(PGX2_NULL_HANDLE)
}

/// Releases any live document, buffer, or corpus handle inside `arena_id`.
pub extern "C" fn pgx2_handle_release(arena_id: u64, handle: u64) -> Pgx2StatusCode {
    with_arena(arena_id, |a| a.release_handle(FfiHandle(handle)))
        .unwrap_or(Pgx2StatusCode::NullOrInvalidHandle)
}

/// Linear scan reference baseline for benchmarking `O(1)` generational slot resolution.
pub fn naive_linear_handle_scan(table: &[(u64, u64)], needle: u64) -> Option<u64> {
    for &(k, v) in table {
        if k == needle {
            return Some(v);
        }
    }
    None
}

/// Generates a deterministic C11 header (`pgx2.h`) describing the zero-unsafe handle-table C-ABI.
pub fn emit_c11_header() -> String {
    let manifest = EngineCapabilityManifest::current();
    let mut h = String::with_capacity(3200);
    h.push_str("#ifndef PGX2_FFI_H\n");
    h.push_str("#define PGX2_FFI_H\n\n");
    h.push_str("#include <stddef.h>\n");
    h.push_str("#include <stdint.h>\n\n");
    h.push_str("#ifdef __cplusplus\nextern \"C\" {\n#endif\n\n");
    h.push_str(&format!(
        "#define PGX2_ENGINE_VERSION_STR \"{}\"\n",
        manifest.engine_version
    ));
    h.push_str(&format!(
        "#define PGX2_ABI_VERSION_HEX 0x{:08X}U\n",
        manifest.abi_version_hex
    ));
    h.push_str("#define PGX2_NULL_HANDLE ((uint64_t)0ULL)\n\n");
    h.push_str("typedef uint64_t pgx2_handle_t;\n\n");
    h.push_str("typedef enum pgx2_status_t {\n");
    h.push_str("    PGX2_STATUS_OK = 0,\n");
    h.push_str("    PGX2_STATUS_NULL_OR_INVALID_HANDLE = 1,\n");
    h.push_str("    PGX2_STATUS_STALE_GENERATION = 2,\n");
    h.push_str("    PGX2_STATUS_WRONG_RESOURCE_KIND = 3,\n");
    h.push_str("    PGX2_STATUS_BUDGET_VIOLATION = 4,\n");
    h.push_str("    PGX2_STATUS_CRYPTO_INTEGRITY_FAULT = 5,\n");
    h.push_str("    PGX2_STATUS_CANCELLED = 6,\n");
    h.push_str("    PGX2_STATUS_DIAGNOSTIC_ERROR = 7,\n");
    h.push_str("    PGX2_STATUS_ARENA_CAPACITY_EXCEEDED = 8\n");
    h.push_str("} pgx2_status_t;\n\n");
    h.push_str("uint32_t pgx2_abi_version(void);\n");
    h.push_str("uint64_t pgx2_arena_create(size_t max_live_handles);\n");
    h.push_str("pgx2_status_t pgx2_arena_destroy(uint64_t arena_id);\n");
    h.push_str("size_t pgx2_arena_live_count(uint64_t arena_id);\n");
    h.push_str("pgx2_status_t pgx2_arena_last_status(uint64_t arena_id);\n\n");
    h.push_str("pgx2_handle_t pgx2_buf_create(uint64_t arena_id);\n");
    h.push_str("pgx2_status_t pgx2_buf_push_u64(uint64_t arena_id, pgx2_handle_t buf, uint64_t word, uint32_t valid_bytes);\n");
    h.push_str("size_t pgx2_buf_len(uint64_t arena_id, pgx2_handle_t buf);\n");
    h.push_str(
        "uint64_t pgx2_buf_read_u64(uint64_t arena_id, pgx2_handle_t buf, size_t byte_offset);\n\n",
    );
    h.push_str("pgx2_handle_t pgx2_doc_open_buffer(uint64_t arena_id, pgx2_handle_t buf);\n");
    h.push_str("pgx2_status_t pgx2_doc_replace_utf16_buffer(uint64_t arena_id, pgx2_handle_t doc, uint32_t start_u16, uint32_t end_u16, pgx2_handle_t utf8_buf);\n");
    h.push_str("pgx2_status_t pgx2_doc_undo(uint64_t arena_id, pgx2_handle_t doc);\n");
    h.push_str("pgx2_status_t pgx2_doc_redo(uint64_t arena_id, pgx2_handle_t doc);\n");
    h.push_str("pgx2_handle_t pgx2_doc_snapshot_text(uint64_t arena_id, pgx2_handle_t doc);\n");
    h.push_str("pgx2_handle_t pgx2_doc_save_pages(uint64_t arena_id, pgx2_handle_t doc);\n");
    h.push_str("pgx2_handle_t pgx2_doc_export_pdf(uint64_t arena_id, pgx2_handle_t doc);\n");
    h.push_str("pgx2_handle_t pgx2_doc_export_docx(uint64_t arena_id, pgx2_handle_t doc);\n");
    h.push_str("pgx2_handle_t pgx2_doc_export_html5(uint64_t arena_id, pgx2_handle_t doc);\n");
    h.push_str("pgx2_handle_t pgx2_doc_export_epub3(uint64_t arena_id, pgx2_handle_t doc);\n");
    h.push_str("pgx2_handle_t pgx2_doc_render_png(uint64_t arena_id, pgx2_handle_t doc, size_t page_index, uint16_t dpi);\n");
    h.push_str("pgx2_status_t pgx2_handle_release(uint64_t arena_id, pgx2_handle_t handle);\n\n");
    h.push_str("#ifdef PGX2_ENABLE_C_POINTER_ADAPTER\n");
    h.push_str("pgx2_status_t pgx2_doc_open_bytes(uint64_t arena_id, const uint8_t *data, size_t len, pgx2_handle_t *out_doc);\n");
    h.push_str("pgx2_status_t pgx2_doc_replace_utf16(uint64_t arena_id, pgx2_handle_t doc, uint32_t start_u16, uint32_t end_u16, const uint8_t *utf8_ptr, size_t utf8_len);\n");
    h.push_str("#endif\n\n");
    h.push_str("#ifdef __cplusplus\n}\n#endif\n\n");
    h.push_str("#endif\n");
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use pgx2::DocumentBuilder;

    #[test]
    fn generational_handle_aba_isolation_and_c11_header_emission() {
        let mut built = DocumentBuilder::a4_korean()
            .heading1("FFI 세대형 핸들 격리 검증")
            .paragraph("Zero-unsafe handle arena roundtrip.")
            .build_editor()
            .unwrap();
        let raw_pages = built.flush_and_save_pages_bytes().unwrap();

        let arena = FfiHandleArena::new(4);
        let budget = SecurityBudget::strict_default();
        let h1 = arena
            .open_document_bytes(&raw_pages, &budget, None)
            .unwrap();
        assert_eq!(h1.slot_index(), 0);
        assert_eq!(h1.generation(), 1);
        assert_eq!(arena.live_handle_count(), 1);

        assert_eq!(
            arena.replace_text_utf16(h1, 0, 0, "[FFI] "),
            Pgx2StatusCode::Ok
        );
        let txt_buf = arena.snapshot_text_buffer(h1).unwrap();
        let txt = String::from_utf8(arena.read_byte_buffer(txt_buf).unwrap()).unwrap();
        assert!(txt.starts_with("[FFI] "));
        assert_eq!(arena.release_handle(txt_buf), Pgx2StatusCode::Ok);

        assert_eq!(arena.release_handle(h1), Pgx2StatusCode::Ok);
        assert_eq!(arena.release_handle(h1), Pgx2StatusCode::StaleGeneration);

        let h2 = arena
            .open_document_bytes(&raw_pages, &budget, None)
            .unwrap();
        assert_eq!(h2.slot_index(), 0);
        assert_eq!(h2.generation(), 2);
        assert_eq!(
            arena.snapshot_text_buffer(h1),
            Err(Pgx2StatusCode::StaleGeneration)
        );

        let pdf_buf = arena.export_pdf_buffer(h2, Some("FFI PDF")).unwrap();
        let pdf_bytes = arena.read_byte_buffer(pdf_buf).unwrap();
        assert!(pdf_bytes.starts_with(b"%PDF-1.7\n"));
        assert_eq!(arena.release_handle(pdf_buf), Pgx2StatusCode::Ok);
        assert_eq!(arena.release_handle(h2), Pgx2StatusCode::Ok);
        assert_eq!(arena.live_handle_count(), 0);

        let hdr = emit_c11_header();
        assert!(hdr.contains("typedef uint64_t pgx2_handle_t;"));
        assert!(hdr.contains("PGX2_STATUS_STALE_GENERATION = 2"));
        assert!(hdr.contains("pgx2_arena_create"));
        assert!(hdr.contains("pgx2_doc_open_buffer"));
    }
}
