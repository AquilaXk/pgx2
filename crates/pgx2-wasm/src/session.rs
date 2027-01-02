#![forbid(unsafe_code)]

//! Safe multi-session state manager for `pgx2-wasm` (both `rlib` and `wasm32` `cdylib`).

use crate::json_util::{escape_json_str, parse_json, JsonValue};
use crate::{compile_full_page_wasm_commands, WasmIncrementalViewport};
use pgx2::{DocumentBuilder, Dpi, Editor, LayoutConfig, Utf16Offset};
use pgx2_contracts::SecurityBudget;
use pgx2_font::FontRegistry;
use std::collections::BTreeMap;
use std::fmt;

/// Maximum `.pages` archive size accepted by `open_bytes` (host office shell 64 MiB contract).
pub const MAX_WASM_DOCUMENT_BYTES: usize = 64 * 1024 * 1024;
/// Minimum finite floating-point DPI accepted by exact-DPI RGBA8 rendering.
pub const MIN_WASM_EXACT_DPI: f32 = 1.0;
/// Maximum finite floating-point DPI accepted by exact-DPI RGBA8 rendering.
pub const MAX_WASM_EXACT_DPI: f32 = 600.0;

/// Structured error returned by `WasmDocSession` operations.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WasmSessionError {
    /// No document is currently open in the session.
    NoDocumentOpen,
    /// Input document size violates the `1..=MAX_WASM_DOCUMENT_BYTES` bound.
    DocumentSizeOutOfBounds {
        /// Actual byte length passed by caller.
        actual: usize,
        /// Maximum permitted byte length.
        max: usize,
    },
    /// Requested page index exceeds the laid-out page count.
    PageOutOfRange {
        /// Requested 0-based page index.
        requested: usize,
        /// Total available pages.
        total: usize,
    },
    /// Invalid or malformed font collection or font bytes.
    FontRegistration(String),
    /// Malformed Copilot edit payload or out-of-range edit index.
    InvalidEditPayload(String),
    /// Invalid, non-finite, or out-of-bounds floating-point DPI argument.
    InvalidDpi(String),
    /// Underlying `pgx2` engine, layout, editing, or export failure.
    Engine(String),
}

impl fmt::Display for WasmSessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoDocumentOpen => write!(f, "no document open"),
            Self::DocumentSizeOutOfBounds { actual, max } => {
                write!(
                    f,
                    "document size {} violates 1..={} byte bound",
                    actual, max
                )
            }
            Self::PageOutOfRange { requested, total } => {
                write!(f, "page {} out of range ({})", requested, total)
            }
            Self::FontRegistration(msg) => write!(f, "font registration failed: {}", msg),
            Self::InvalidEditPayload(msg) => write!(f, "invalid edit payload: {}", msg),
            Self::InvalidDpi(msg) => write!(f, "invalid DPI: {}", msg),
            Self::Engine(msg) => write!(f, "{}", msg),
        }
    }
}

impl std::error::Error for WasmSessionError {}

/// Real layout caret bounding box in CSS pixels at the requested DPI.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CaretRect {
    /// Horizontal caret position in pixels from the page left edge.
    pub x: f32,
    /// Vertical caret top position in pixels from the page top edge.
    pub y: f32,
    /// Caret width in pixels.
    pub width: f32,
    /// Caret height in pixels matching the active line height.
    pub height: f32,
    /// Zero-based page index containing the caret.
    pub page_index: usize,
    /// Clamped UTF-16 offset used to resolve the caret geometry.
    pub utf16_offset: u32,
}

/// A single isolated document session inside the WASM runtime.
pub struct WasmDocSession {
    pub(crate) editor: Option<Editor>,
    pub(crate) font_registry: FontRegistry,
    pub(crate) registered_fonts: Vec<String>,
    pub(crate) viewport: WasmIncrementalViewport,
    pub(crate) last_rgba: Vec<u8>,
    pub(crate) last_rgba_w: u32,
    pub(crate) last_rgba_h: u32,
    pub(crate) last_out: Vec<u8>,
    pub(crate) last_error: Vec<u8>,
    pub(crate) caret_utf16: u32,
    pub(crate) ime_range: Option<(u32, u32)>,
    pub(crate) revision: u64,
    pub(crate) dirty: bool,
}

impl Default for WasmDocSession {
    fn default() -> Self {
        Self::new()
    }
}

impl WasmDocSession {
    /// Creates an empty WASM document session with no open document.
    pub fn new() -> Self {
        Self {
            editor: None,
            font_registry: FontRegistry::new(),
            registered_fonts: Vec::new(),
            viewport: WasmIncrementalViewport::new(96),
            last_rgba: Vec::new(),
            last_rgba_w: 0,
            last_rgba_h: 0,
            last_out: Vec::new(),
            last_error: Vec::new(),
            caret_utf16: 0,
            ime_range: None,
            revision: 0,
            dirty: false,
        }
    }

    pub(crate) fn clear_error(&mut self) {
        self.last_error.clear();
    }

    pub(crate) fn fail(&mut self, err: WasmSessionError) -> WasmSessionError {
        self.last_error = err.to_string().into_bytes();
        err
    }

    pub(crate) fn invalidate_raster_cache(&mut self) {
        if let Some(ed) = self.editor.as_mut() {
            ed.clear_render_cache();
        }
        self.viewport = WasmIncrementalViewport::new(96);
    }

    /// Returns the UTF-8 error message from the most recent failed call.
    pub fn last_error_bytes(&self) -> &[u8] {
        &self.last_error
    }

    /// Returns the most recently rendered RGBA8 pixel buffer.
    pub fn last_rgba_bytes(&self) -> &[u8] {
        &self.last_rgba
    }

    /// Returns `(width, height)` in pixels of the most recently rendered RGBA8 buffer.
    pub fn last_rgba_dims(&self) -> (u32, u32) {
        (self.last_rgba_w, self.last_rgba_h)
    }

    /// Returns the most recently generated output buffer (PDF, DOCX, HTML, PGXW, or JSON).
    pub fn last_out_bytes(&self) -> &[u8] {
        &self.last_out
    }

    /// Updates the session's active caret offset in UTF-16 code units.
    pub fn set_caret_utf16(&mut self, offset: u32) {
        let clamped = if let Some(ed) = self.editor.as_ref() {
            let max_u16 = ed.session().snapshot().text.encode_utf16().count() as u32;
            offset.min(max_u16)
        } else {
            offset
        };
        self.caret_utf16 = clamped;
    }

    /// Returns the session's current UTF-16 caret offset.
    pub fn caret_utf16(&self) -> u32 {
        self.caret_utf16
    }

    pub(crate) fn apply_font_registry(&self, ed: &mut Editor) {
        let mut cfg = LayoutConfig::default();
        if self.font_registry.face_count() > 0 {
            let reg = self.font_registry.clone();
            if let Some((rid, f0)) = reg.resolve_font_style("HelveticaNeue", false, false, false) {
                cfg.primary_registry_face_id = rid;
                cfg.shaping_face = Some(f0.clone());
            } else if let Some(f0) = reg.face(0).cloned() {
                cfg.primary_registry_face_id = 0;
                cfg.shaping_face = Some(f0);
            }
            if let Some((_, fb)) = reg.resolve_font_style("HelveticaNeue", true, false, false) {
                cfg.bold_shaping_face = Some(fb.clone());
            }
            cfg.font_registry = Some(reg);
        }
        *ed.layout_config_mut() = cfg;
        ed.clear_render_cache();
    }

    /// Registers an SFNT (`.ttf`/`.otf`) or TrueType Collection (`.ttc`) font into this session.
    pub fn register_font_bytes(
        &mut self,
        family: &str,
        bytes: Vec<u8>,
        face_index: usize,
    ) -> Result<(), WasmSessionError> {
        self.clear_error();
        let budget = SecurityBudget::strict_default();
        let face_id = if bytes.len() >= 12 && &bytes[0..4] == b"ttcf" {
            let ids = self
                .font_registry
                .register_font_collection_bytes(bytes, &budget)
                .map_err(|e| self.fail(WasmSessionError::FontRegistration(e.to_string())))?;
            ids.get(face_index)
                .copied()
                .or_else(|| ids.first().copied())
                .ok_or_else(|| {
                    self.fail(WasmSessionError::FontRegistration(
                        "empty TTC collection".to_string(),
                    ))
                })?
        } else {
            self.font_registry
                .register_font_bytes(bytes, face_index, &budget)
                .map_err(|e| self.fail(WasmSessionError::FontRegistration(e.to_string())))?
        };
        let trimmed = family.trim();
        if !trimmed.is_empty() {
            self.font_registry.add_alias(trimmed, face_id);
            if !self.registered_fonts.iter().any(|f| f == trimmed) {
                self.registered_fonts.push(trimmed.to_string());
            }
        }
        if let Some(mut ed) = self.editor.take() {
            self.apply_font_registry(&mut ed);
            self.editor = Some(ed);
        }
        Ok(())
    }

    /// Opens a `.pages` archive from raw bytes and returns its laid-out page count.
    pub fn open_bytes(&mut self, bytes: &[u8]) -> Result<usize, WasmSessionError> {
        self.clear_error();
        if bytes.is_empty() || bytes.len() > MAX_WASM_DOCUMENT_BYTES {
            return Err(self.fail(WasmSessionError::DocumentSizeOutOfBounds {
                actual: bytes.len(),
                max: MAX_WASM_DOCUMENT_BYTES,
            }));
        }
        let budget = SecurityBudget::strict_default();
        let mut ed = Editor::open_bytes_with_budget(bytes, &budget)
            .map_err(|e| self.fail(WasmSessionError::Engine(e.to_string())))?;
        self.apply_font_registry(&mut ed);
        let (scene, _) = ed
            .layout(Dpi::Css96)
            .map_err(|e| self.fail(WasmSessionError::Engine(e.to_string())))?;
        let count = scene.pages.len().max(1);
        self.editor = Some(ed);
        self.viewport = WasmIncrementalViewport::new(96);
        self.caret_utf16 = 0;
        self.revision += 1;
        self.dirty = false;
        Ok(count)
    }

    /// Creates a new blank A4 document in the session and returns its page count (`1`).
    pub fn create_blank(&mut self) -> Result<usize, WasmSessionError> {
        self.clear_error();
        let mut ed = DocumentBuilder::a4_korean()
            .paragraph("")
            .build_editor()
            .map_err(|e| self.fail(WasmSessionError::Engine(e.to_string())))?;
        self.apply_font_registry(&mut ed);
        self.editor = Some(ed);
        self.viewport = WasmIncrementalViewport::new(96);
        self.caret_utf16 = 0;
        self.revision += 1;
        self.dirty = false;
        Ok(1)
    }

    /// Creates a rich multi-feature synthetic sample `.pages` document in the session
    /// and returns its laid-out page count.
    pub fn create_sample(&mut self) -> Result<usize, WasmSessionError> {
        self.clear_error();
        let mut ed = pgx2::build_sample_editor()
            .map_err(|e| self.fail(WasmSessionError::Engine(e.to_string())))?;
        self.apply_font_registry(&mut ed);
        let (scene, _) = ed
            .layout(Dpi::Css96)
            .map_err(|e| self.fail(WasmSessionError::Engine(e.to_string())))?;
        let count = scene.pages.len().max(1);
        self.editor = Some(ed);
        self.viewport = WasmIncrementalViewport::new(96);
        self.caret_utf16 = 0;
        self.revision += 1;
        self.dirty = false;
        Ok(count)
    }

    /// Returns the laid-out page count of the currently open document.
    pub fn page_count(&mut self) -> Result<usize, WasmSessionError> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            return Err(self.fail(WasmSessionError::NoDocumentOpen));
        };
        let (scene, _) = match ed.layout(Dpi::Css96) {
            Ok(v) => v,
            Err(e) => return Err(self.fail(WasmSessionError::Engine(e.to_string()))),
        };
        Ok(scene.pages.len())
    }

    /// Rasterizes a page into the session's RGBA8 framebuffer and returns `(width, height)`.
    ///
    /// Supports exact arbitrary DPIs (`36..=600`) without coarse quantization and uses
    /// incremental dirty-tile caching for viewport DPIs (`>= 72`) while preserving 0-LSB
    /// pixel parity with native rendering.
    pub fn render_page_rgba(
        &mut self,
        page_idx: usize,
        dpi: u32,
    ) -> Result<(u32, u32), WasmSessionError> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            return Err(self.fail(WasmSessionError::NoDocumentOpen));
        };
        let dpi_enum = map_dpi(dpi);
        let exact_dpi = dpi_enum.ppi().max(36) as u32;
        let img = if exact_dpi < 72 {
            match ed.render_page_rgba(page_idx, dpi_enum) {
                Ok((img, _)) => img,
                Err(e) => return Err(self.fail(WasmSessionError::Engine(e.to_string()))),
            }
        } else {
            match ed.render_page_incremental_rgba(page_idx, dpi_enum) {
                Ok((img, _, _)) => img,
                Err(e) => return Err(self.fail(WasmSessionError::Engine(e.to_string()))),
            }
        };
        self.last_rgba_w = img.width;
        self.last_rgba_h = img.height;
        self.last_rgba = img.rgba;
        Ok((self.last_rgba_w, self.last_rgba_h))
    }

    /// Rasterizes a page at an exact floating-point DPI into the session's RGBA8 framebuffer
    /// and returns `(width, height)`.
    ///
    /// Preserves fractional Retina / HiDPI scaling without integer-DPI quantization while
    /// enforcing finite `1.0..=600.0` DPI bounds, `SecurityBudget::strict_default()`, and the
    /// `64 MiB` (`MAX_WASM_DOCUMENT_BYTES`) transfer cap (Fail-Closed).
    pub fn render_page_scene_rgba_exact_dpi(
        &mut self,
        page_idx: usize,
        dpi: f32,
    ) -> Result<(u32, u32), WasmSessionError> {
        self.clear_error();
        let exact_dpi = match validate_exact_dpi(dpi) {
            Ok(v) => v,
            Err(err) => return Err(self.fail(err)),
        };
        let Some(ed) = self.editor.as_mut() else {
            return Err(self.fail(WasmSessionError::NoDocumentOpen));
        };
        let layout_dpi = map_dpi(exact_dpi.round().clamp(36.0, MAX_WASM_EXACT_DPI) as u32);
        let (scene, _) = match ed.layout(layout_dpi) {
            Ok(v) => v,
            Err(e) => return Err(self.fail(WasmSessionError::Engine(e.to_string()))),
        };
        let Some(page) = scene.pages.get(page_idx) else {
            let total = scene.pages.len();
            return Err(self.fail(WasmSessionError::PageOutOfRange {
                requested: page_idx,
                total,
            }));
        };
        let (img, _) = match crate::render_page_scene_rgba_exact_dpi(page, exact_dpi) {
            Ok(v) => v,
            Err(err) => return Err(self.fail(err)),
        };
        self.last_rgba_w = img.width;
        self.last_rgba_h = img.height;
        self.last_rgba = img.rgba;
        Ok((self.last_rgba_w, self.last_rgba_h))
    }

    /// Compiles a page into a `PGXW` binary Canvas2D command stream stored in `last_out`.
    pub fn render_pgxw(&mut self, page_idx: usize, dpi: u32) -> Result<usize, WasmSessionError> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            return Err(self.fail(WasmSessionError::NoDocumentOpen));
        };
        let dpi_enum = map_dpi(dpi);
        let (scene, _) = match ed.layout(dpi_enum) {
            Ok(v) => v,
            Err(e) => return Err(self.fail(WasmSessionError::Engine(e.to_string()))),
        };
        let Some(page) = scene.pages.get(page_idx) else {
            let total = scene.pages.len();
            return Err(self.fail(WasmSessionError::PageOutOfRange {
                requested: page_idx,
                total,
            }));
        };
        let frame = compile_full_page_wasm_commands(page, dpi.clamp(36, 300));
        self.last_out = frame.bytes;
        Ok(self.last_out.len())
    }

    /// Computes real layout caret coordinates in pixels for `utf16_offset` (or the session caret).
    pub fn get_caret_rect(
        &mut self,
        utf16_offset: Option<u32>,
        dpi: u32,
    ) -> Result<CaretRect, WasmSessionError> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            return Err(self.fail(WasmSessionError::NoDocumentOpen));
        };
        let dpi_val = dpi.clamp(36, 300);
        let dpi_enum = map_dpi(dpi_val);
        let (scene, _) = match ed.layout(dpi_enum) {
            Ok(v) => v,
            Err(e) => return Err(self.fail(WasmSessionError::Engine(e.to_string()))),
        };
        let total_u16 = ed.session().snapshot().text.encode_utf16().count() as u32;
        let target = utf16_offset.unwrap_or(self.caret_utf16).min(total_u16);
        let scale = (dpi_val as f32) / 72.0;

        let mut best: Option<(usize, f32, f32, f32)> = None;
        for (p_idx, page) in scene.pages.iter().enumerate() {
            for line in &page.lines {
                if target >= line.utf16_start && target <= line.utf16_end {
                    let dx_pt = compute_line_caret_dx_pt(line, target);
                    let x_pt = line.x.to_f32() + dx_pt;
                    let y_pt = line.y.to_f32();
                    let h_pt = line.height.to_f32().max(line.font_size.to_f32()).max(12.0);
                    best = Some((p_idx, x_pt, y_pt, h_pt));
                    break;
                }
            }
            if best.is_some() {
                break;
            }
        }

        let (page_index, x_pt, y_pt, h_pt) = if let Some(found) = best {
            found
        } else if let Some((p_idx, last_line)) = scene
            .pages
            .iter()
            .enumerate()
            .rev()
            .find_map(|(pi, p)| p.lines.last().map(|l| (pi, l)))
        {
            let dx_pt = if target >= last_line.utf16_end {
                last_line.width.to_f32()
            } else {
                compute_line_caret_dx_pt(last_line, target)
            };
            (
                p_idx,
                last_line.x.to_f32() + dx_pt,
                last_line.y.to_f32(),
                last_line
                    .height
                    .to_f32()
                    .max(last_line.font_size.to_f32())
                    .max(12.0),
            )
        } else {
            let left_pt = scene
                .pages
                .first()
                .map(|p| p.left_margin.to_f32())
                .unwrap_or(72.0);
            (0usize, left_pt, 72.0, 16.0)
        };

        Ok(CaretRect {
            x: (x_pt * scale * 100.0).round() / 100.0,
            y: (y_pt * scale * 100.0).round() / 100.0,
            width: (2.0 * (dpi_val as f32 / 96.0)).max(1.5),
            height: (h_pt * scale * 100.0).round() / 100.0,
            page_index,
            utf16_offset: target,
        })
    }

    /// Serializes the real layout caret rectangle into `last_out` as JSON.
    pub fn get_caret_rect_json(
        &mut self,
        utf16_offset: Option<u32>,
        dpi: u32,
    ) -> Result<usize, WasmSessionError> {
        let rect = self.get_caret_rect(utf16_offset, dpi)?;
        let json = format!(
            "{{\"x\":{:.2},\"y\":{:.2},\"width\":{:.2},\"height\":{:.2},\"pageIndex\":{},\"utf16Offset\":{}}}",
            rect.x, rect.y, rect.width, rect.height, rect.page_index, rect.utf16_offset
        );
        self.last_out = json.into_bytes();
        Ok(self.last_out.len())
    }

    /// Reads a range of body paragraphs `[start_para .. start_para + count)` into `last_out` as JSON.
    pub fn read_paragraph_range_json(
        &mut self,
        start_para: u32,
        count: u32,
    ) -> Result<usize, WasmSessionError> {
        self.clear_error();
        let Some(ed) = self.editor.as_ref() else {
            return Err(self.fail(WasmSessionError::NoDocumentOpen));
        };
        let text = ed.session().snapshot().text.clone();
        let spans = compute_paragraph_utf16_spans(&text);
        let total = spans.len();
        let start = (start_para as usize).min(total);
        let end = start.saturating_add(count as usize).min(total);

        let mut json = format!(
            "{{\"totalParagraphs\":{},\"start\":{},\"paragraphs\":[",
            total, start
        );
        for (idx, (s_u16, e_u16, slice)) in spans[start..end].iter().enumerate() {
            if idx > 0 {
                json.push(',');
            }
            json.push_str(&format!(
                "{{\"index\":{},\"startUtf16\":{},\"endUtf16\":{},\"text\":\"{}\"}}",
                start + idx,
                s_u16,
                e_u16,
                escape_json_str(slice)
            ));
        }
        json.push_str("]}");
        self.last_out = json.into_bytes();
        Ok(self.last_out.len())
    }

    /// Applies structured Copilot edits (`paragraphIndex` or `startUtf16`/`endUtf16`) in reverse offset order.
    pub fn apply_copilot_edits(&mut self, edits_json: &str) -> Result<usize, WasmSessionError> {
        self.clear_error();
        let parsed = parse_copilot_edits_json(edits_json)
            .map_err(|msg| self.fail(WasmSessionError::InvalidEditPayload(msg)))?;
        let Some(ed) = self.editor.as_mut() else {
            return Err(self.fail(WasmSessionError::NoDocumentOpen));
        };
        let snapshot_text = ed.session().snapshot().text.clone();
        let para_spans = compute_paragraph_utf16_spans(&snapshot_text);
        let total_u16 = snapshot_text.encode_utf16().count() as u32;

        let mut resolved: Vec<(u32, u32, String)> = Vec::with_capacity(parsed.len());
        for edit in parsed {
            match edit {
                ParsedCopilotEdit::Paragraph { index, text } => {
                    if index < para_spans.len() {
                        let (s, e, _) = para_spans[index];
                        resolved.push((s, e, text));
                    } else if index == para_spans.len() {
                        let prefix = if total_u16 > 0 { "\n" } else { "" };
                        resolved.push((total_u16, total_u16, format!("{}{}", prefix, text)));
                    } else {
                        return Err(self.fail(WasmSessionError::InvalidEditPayload(format!(
                            "paragraphIndex {} out of bounds (total {})",
                            index,
                            para_spans.len()
                        ))));
                    }
                }
                ParsedCopilotEdit::Utf16Range { start, end, text } => {
                    let s = start.min(total_u16);
                    let e = end.min(total_u16).max(s);
                    resolved.push((s, e, text));
                }
            }
        }

        resolved.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
        let applied = resolved.len();
        let mut last_caret = self.caret_utf16;
        for (start, end, text) in resolved {
            let added_u16 = text.encode_utf16().count() as u32;
            if let Err(e) = ed.session_mut().replace_text_utf16(
                Utf16Offset(start),
                Utf16Offset(end),
                &text,
                "copilot_edit",
            ) {
                return Err(self.fail(WasmSessionError::Engine(e.to_string())));
            }
            last_caret = start.saturating_add(added_u16);
        }
        if applied > 0 {
            self.caret_utf16 = last_caret;
            self.revision += 1;
            self.dirty = true;
        }
        let json = format!(
            "{{\"applied\":{},\"revision\":{},\"dirty\":{}}}",
            applied, self.revision, self.dirty
        );
        self.last_out = json.into_bytes();
        Ok(self.last_out.len())
    }

    /// Replaces UTF-16 range `[start..end)` with `text` and advances the session caret.
    pub fn edit_replace_utf16(
        &mut self,
        start: u32,
        end: u32,
        text: &str,
    ) -> Result<(), WasmSessionError> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            return Err(self.fail(WasmSessionError::NoDocumentOpen));
        };
        if let Err(e) = ed.session_mut().replace_text_utf16(
            Utf16Offset(start),
            Utf16Offset(end),
            text,
            "wasm_edit",
        ) {
            return Err(self.fail(WasmSessionError::Engine(e.to_string())));
        }
        self.caret_utf16 = start.saturating_add(text.encode_utf16().count() as u32);
        self.revision += 1;
        self.dirty = true;
        Ok(())
    }

    /// Undoes the most recent edit transaction.
    pub fn undo(&mut self) -> Result<(), WasmSessionError> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            return Err(self.fail(WasmSessionError::NoDocumentOpen));
        };
        if let Err(e) = ed.undo() {
            return Err(self.fail(WasmSessionError::Engine(e.to_string())));
        }
        let max_u16 = ed.session().snapshot().text.encode_utf16().count() as u32;
        self.caret_utf16 = self.caret_utf16.min(max_u16);
        self.revision += 1;
        self.dirty = true;
        Ok(())
    }

    /// Redoes the most recently undone edit transaction.
    pub fn redo(&mut self) -> Result<(), WasmSessionError> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            return Err(self.fail(WasmSessionError::NoDocumentOpen));
        };
        if let Err(e) = ed.redo() {
            return Err(self.fail(WasmSessionError::Engine(e.to_string())));
        }
        let max_u16 = ed.session().snapshot().text.encode_utf16().count() as u32;
        self.caret_utf16 = self.caret_utf16.min(max_u16);
        self.revision += 1;
        self.dirty = true;
        Ok(())
    }

    /// Exports the open document to PDF 1.7 bytes stored in `last_out`.
    pub fn export_pdf(&mut self) -> Result<usize, WasmSessionError> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            return Err(self.fail(WasmSessionError::NoDocumentOpen));
        };
        let (pdf, _, _) = match ed.export_pdf_bytes(Some("PGX2 WASM Export")) {
            Ok(v) => v,
            Err(e) => return Err(self.fail(WasmSessionError::Engine(e.to_string()))),
        };
        self.last_out = pdf;
        Ok(self.last_out.len())
    }

    /// Serializes the open document back to `.pages` archive bytes stored in `last_out`.
    pub fn save_pages(&mut self) -> Result<usize, WasmSessionError> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            return Err(self.fail(WasmSessionError::NoDocumentOpen));
        };
        let bytes = match ed.flush_and_save_pages_bytes() {
            Ok(v) => v,
            Err(e) => return Err(self.fail(WasmSessionError::Engine(e.to_string()))),
        };
        self.last_out = bytes;
        self.dirty = false;
        Ok(self.last_out.len())
    }

    /// Exports the open document to OOXML `.docx` bytes stored in `last_out`.
    pub fn export_docx(&mut self) -> Result<usize, WasmSessionError> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            return Err(self.fail(WasmSessionError::NoDocumentOpen));
        };
        let (docx, _) = match ed.export_docx_bytes(Some("PGX2 Export")) {
            Ok(v) => v,
            Err(e) => return Err(self.fail(WasmSessionError::Engine(e.to_string()))),
        };
        self.last_out = docx;
        Ok(self.last_out.len())
    }

    /// Exports the open document to standalone HTML5 UTF-8 bytes stored in `last_out`.
    pub fn export_html(&mut self) -> Result<usize, WasmSessionError> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            return Err(self.fail(WasmSessionError::NoDocumentOpen));
        };
        let (html, _) = match ed.export_html5(Some("PGX2 Export")) {
            Ok(v) => v,
            Err(e) => return Err(self.fail(WasmSessionError::Engine(e.to_string()))),
        };
        self.last_out = html.into_bytes();
        Ok(self.last_out.len())
    }

    /// Writes the current document state JSON (`dirty`, `revision`, `pageCount`, `charCount`, undo/redo) into `last_out`.
    pub fn get_state_json(&mut self) -> Result<usize, WasmSessionError> {
        self.clear_error();
        let (page_count, char_count, can_undo, can_redo) = if let Some(ed) = self.editor.as_mut() {
            let pc = ed
                .layout(Dpi::Css96)
                .map(|(s, _)| s.pages.len())
                .unwrap_or(0);
            let cc = ed.session().snapshot().text.encode_utf16().count();
            (
                pc,
                cc,
                ed.session_mut().undo_depth() > 0,
                ed.session_mut().redo_depth() > 0,
            )
        } else {
            (0, 0, false, false)
        };
        let json = format!(
            "{{\"dirty\":{},\"revision\":{},\"pageCount\":{},\"charCount\":{},\"caretUtf16\":{},\"canUndo\":{},\"canRedo\":{},\"fileName\":\"Document.pages\"}}",
            self.dirty,
            self.revision,
            page_count,
            char_count,
            self.caret_utf16,
            can_undo,
            can_redo
        );
        self.last_out = json.into_bytes();
        Ok(self.last_out.len())
    }
}

pub(crate) fn compute_line_caret_dx_pt(line: &pgx2_layout::PositionedLine, target_u16: u32) -> f32 {
    let local_u16 = target_u16.saturating_sub(line.utf16_start);
    if local_u16 == 0 {
        return 0.0;
    }
    let span_u16 = line.utf16_end.saturating_sub(line.utf16_start);
    if span_u16 == 0 || local_u16 >= span_u16 {
        return line.width.to_f32().max(0.0);
    }
    if let Some(shaped) = line.shaped.as_ref() {
        let mut adv_q26: i64 = 0;
        for g in &shaped.glyphs {
            if g.cluster_utf16 < local_u16 {
                adv_q26 += i64::from(g.x_advance.0);
            }
        }
        let adv_pt = (adv_q26 as f32) / 64.0;
        if adv_pt > 0.0 {
            return adv_pt.min(line.width.to_f32().max(adv_pt));
        }
    }
    let ratio = (local_u16 as f32) / (span_u16 as f32);
    line.width.to_f32().max(0.0) * ratio
}

fn compute_paragraph_utf16_spans(text: &str) -> Vec<(u32, u32, &str)> {
    let mut out = Vec::new();
    let mut start_byte = 0usize;
    let mut start_u16 = 0u32;
    let mut cur_u16 = 0u32;
    for (idx, ch) in text.char_indices() {
        if ch == '\n' {
            out.push((start_u16, cur_u16, &text[start_byte..idx]));
            cur_u16 += 1;
            start_u16 = cur_u16;
            start_byte = idx + 1;
        } else {
            cur_u16 += ch.len_utf16() as u32;
        }
    }
    out.push((start_u16, cur_u16, &text[start_byte..]));
    out
}

pub(crate) enum ParsedCopilotEdit {
    Paragraph { index: usize, text: String },
    Utf16Range { start: u32, end: u32, text: String },
}

pub(crate) fn parse_copilot_edits_json(raw: &str) -> Result<Vec<ParsedCopilotEdit>, String> {
    let val = parse_json(raw)?;
    let arr = match &val {
        JsonValue::Array(items) => items.as_slice(),
        JsonValue::Object(map) => map
            .get("edits")
            .and_then(JsonValue::as_array)
            .ok_or_else(|| "missing 'edits' array".to_string())?,
        _ => return Err("expected JSON array or object with 'edits'".to_string()),
    };
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let obj = item
            .as_object()
            .ok_or_else(|| "expected object for edit item".to_string())?;
        let text = obj
            .get("text")
            .or_else(|| obj.get("replacement"))
            .and_then(JsonValue::as_str)
            .ok_or_else(|| "edit object missing 'text'".to_string())?
            .to_string();
        if let Some(index) = obj
            .get("paragraphIndex")
            .or_else(|| obj.get("index"))
            .and_then(JsonValue::as_usize)
        {
            out.push(ParsedCopilotEdit::Paragraph { index, text });
            continue;
        }
        let start = obj
            .get("startUtf16")
            .or_else(|| obj.get("start"))
            .and_then(JsonValue::as_u32);
        let end = obj
            .get("endUtf16")
            .or_else(|| obj.get("end"))
            .and_then(JsonValue::as_u32);
        if let (Some(start), Some(end)) = (start, end) {
            out.push(ParsedCopilotEdit::Utf16Range { start, end, text });
            continue;
        }
        return Err("edit object requires 'paragraphIndex' or 'startUtf16'+'endUtf16'".to_string());
    }
    Ok(out)
}

/// Validates whether raw bytes represent a valid `.pages` (IWA or Pages '09) container.
pub fn verify_pages_bytes(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.len() > MAX_WASM_DOCUMENT_BYTES {
        return false;
    }
    let budget = SecurityBudget::strict_default();
    Editor::open_bytes_with_budget(bytes, &budget).is_ok()
}

/// Inspects raw archive bytes and returns JSON describing format kind and `.iwpv2` encryption state.
pub fn inspect_bytes_json(bytes: &[u8]) -> String {
    if bytes.is_empty() || bytes.len() > MAX_WASM_DOCUMENT_BYTES {
        return "{\"valid\":false,\"encrypted\":false,\"formatKind\":\"invalid\",\"passwordHint\":null,\"iterations\":0,\"encryptedEntryCount\":0}".to_string();
    }
    let budget = SecurityBudget::strict_default();
    let (format_kind, enc_summary) = match Editor::inspect_bytes(bytes) {
        Ok(res) => res,
        Err(_) => {
            return "{\"valid\":false,\"encrypted\":false,\"formatKind\":\"unknown\",\"passwordHint\":null,\"iterations\":0,\"encryptedEntryCount\":0}".to_string();
        }
    };
    let plist_encrypted =
        Editor::detect_properties_plist_encrypted(bytes, &budget).unwrap_or(false);
    let encrypted = format_kind.is_encrypted() || enc_summary.is_some() || plist_encrypted;
    let valid = encrypted || verify_pages_bytes(bytes);
    let kind_str = format!("{:?}", format_kind);
    let hint_json = match enc_summary
        .as_ref()
        .and_then(|s| s.password_hint.as_deref())
    {
        Some(h) if !h.is_empty() => format!("\"{}\"", escape_json_str(h)),
        _ => "null".to_string(),
    };
    let iterations = enc_summary
        .as_ref()
        .map(|s| s.pbkdf2_iterations)
        .unwrap_or(0);
    let enc_count = enc_summary
        .as_ref()
        .map(|s| s.encrypted_members.len())
        .unwrap_or(0);
    format!(
        "{{\"valid\":{},\"encrypted\":{},\"formatKind\":\"{}\",\"passwordHint\":{},\"iterations\":{},\"encryptedEntryCount\":{}}}",
        valid,
        encrypted,
        escape_json_str(&kind_str),
        hint_json,
        iterations,
        enc_count
    )
}

pub(crate) fn validate_exact_dpi(dpi: f32) -> Result<f32, WasmSessionError> {
    if !dpi.is_finite() || !(MIN_WASM_EXACT_DPI..=MAX_WASM_EXACT_DPI).contains(&dpi) {
        return Err(WasmSessionError::InvalidDpi(format!(
            "DPI {} violates finite {}..={} bound",
            dpi, MIN_WASM_EXACT_DPI, MAX_WASM_EXACT_DPI
        )));
    }
    Ok(dpi)
}

pub(crate) fn map_dpi(dpi: u32) -> Dpi {
    let clamped = dpi.clamp(36, 600);
    match clamped {
        72 => Dpi::Points72,
        96 => Dpi::Css96,
        144 => Dpi::Retina144,
        300 => Dpi::Print300,
        other => Dpi::Custom(other as u16),
    }
}

/// Multi-session handle table used by the `wasm32` C-ABI layer.
pub struct WasmSessionStore {
    next_id: u32,
    sessions: BTreeMap<u32, WasmDocSession>,
}

impl Default for WasmSessionStore {
    fn default() -> Self {
        Self::new()
    }
}

impl WasmSessionStore {
    /// Creates an empty session store.
    pub fn new() -> Self {
        Self {
            next_id: 1,
            sessions: BTreeMap::new(),
        }
    }

    /// Allocates a new session and returns its non-zero handle.
    pub fn create(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        self.sessions.insert(id, WasmDocSession::new());
        id
    }

    /// Returns a shared reference to the session for `id`.
    pub fn get(&self, id: u32) -> Option<&WasmDocSession> {
        self.sessions.get(&id)
    }

    /// Returns a mutable reference to the session for `id`.
    pub fn get_mut(&mut self, id: u32) -> Option<&mut WasmDocSession> {
        self.sessions.get_mut(&id)
    }

    /// Removes and drops the session for `id`, returning `true` if it existed.
    pub fn remove(&mut self, id: u32) -> bool {
        self.sessions.remove(&id).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wasm_session_real_caret_rect_and_copilot_rpcs() {
        let mut sess = WasmDocSession::new();
        assert_eq!(sess.create_blank().unwrap(), 1);
        sess.edit_replace_utf16(0, 0, "First paragraph\nSecond paragraph")
            .unwrap();
        let r0 = sess.get_caret_rect(Some(0), 96).unwrap();
        let r5 = sess.get_caret_rect(Some(5), 96).unwrap();
        let r20 = sess.get_caret_rect(Some(20), 96).unwrap();
        assert!(r5.x > r0.x, "caret x should advance along line");
        assert!(r20.y > r0.y, "caret y should move down on second paragraph");

        let range_len = sess.read_paragraph_range_json(0, 10).unwrap();
        let range_json = std::str::from_utf8(&sess.last_out_bytes()[..range_len]).unwrap();
        assert!(range_json.contains("\"totalParagraphs\":2"));
        assert!(range_json.contains("First paragraph"));
        assert!(range_json.contains("Second paragraph"));

        let edit_len = sess
            .apply_copilot_edits(
                r#"{"edits":[{"paragraphIndex":1,"text":"Updated second paragraph"}]}"#,
            )
            .unwrap();
        let edit_json = std::str::from_utf8(&sess.last_out_bytes()[..edit_len]).unwrap();
        assert!(edit_json.contains("\"applied\":1"));

        let range_len2 = sess.read_paragraph_range_json(1, 1).unwrap();
        let range_json2 = std::str::from_utf8(&sess.last_out_bytes()[..range_len2]).unwrap();
        assert!(range_json2.contains("Updated second paragraph"));
    }
}
