#![forbid(unsafe_code)]

//! Safe multi-session state manager for `pgx2-wasm` (both `rlib` and `wasm32` `cdylib`).

use crate::{compile_full_page_wasm_commands, WasmIncrementalViewport};
use pgx2::{DocumentBuilder, Dpi, Editor, LayoutConfig, Utf16Offset};
use pgx2_contracts::SecurityBudget;
use pgx2_font::FontRegistry;
use std::collections::BTreeMap;

/// Maximum `.pages` archive size accepted by `open_bytes` (ConsorsOffice 64 MiB contract).
pub const MAX_WASM_DOCUMENT_BYTES: usize = 64 * 1024 * 1024;

/// A single isolated document session inside the WASM runtime.
pub struct WasmDocSession {
    editor: Option<Editor>,
    font_registry: FontRegistry,
    viewport: WasmIncrementalViewport,
    last_rgba: Vec<u8>,
    last_rgba_w: u32,
    last_rgba_h: u32,
    last_out: Vec<u8>,
    last_error: Vec<u8>,
    revision: u64,
    dirty: bool,
}

impl Default for WasmDocSession {
    fn default() -> Self {
        Self::new()
    }
}

impl WasmDocSession {
    pub fn new() -> Self {
        Self {
            editor: None,
            font_registry: FontRegistry::new(),
            viewport: WasmIncrementalViewport::new(96),
            last_rgba: Vec::new(),
            last_rgba_w: 0,
            last_rgba_h: 0,
            last_out: Vec::new(),
            last_error: Vec::new(),
            revision: 0,
            dirty: false,
        }
    }

    fn clear_error(&mut self) {
        self.last_error.clear();
    }

    fn set_error(&mut self, msg: impl Into<String>) {
        self.last_error = msg.into().into_bytes();
    }

    pub fn last_error_bytes(&self) -> &[u8] {
        &self.last_error
    }

    pub fn last_rgba_bytes(&self) -> &[u8] {
        &self.last_rgba
    }

    pub fn last_rgba_dims(&self) -> (u32, u32) {
        (self.last_rgba_w, self.last_rgba_h)
    }

    pub fn last_out_bytes(&self) -> &[u8] {
        &self.last_out
    }

    fn apply_font_registry(&self, ed: &mut Editor) {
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
        ed.layout_cfg = cfg;
    }

    pub fn register_font_bytes(
        &mut self,
        family: &str,
        bytes: Vec<u8>,
        face_index: usize,
    ) -> Result<(), String> {
        self.clear_error();
        let budget = SecurityBudget::strict_default();
        let face_id = if bytes.len() >= 12 && &bytes[0..4] == b"ttcf" {
            let ids = self
                .font_registry
                .register_font_collection_bytes(bytes, &budget)
                .map_err(|e| e.to_string())?;
            ids.get(face_index)
                .copied()
                .or_else(|| ids.first().copied())
                .ok_or_else(|| "empty TTC collection".to_string())?
        } else {
            self.font_registry
                .register_font_bytes(bytes, face_index, &budget)
                .map_err(|e| e.to_string())?
        };
        if !family.trim().is_empty() {
            self.font_registry.add_alias(family.trim(), face_id);
        }
        if let Some(mut ed) = self.editor.take() {
            self.apply_font_registry(&mut ed);
            self.editor = Some(ed);
        }
        Ok(())
    }

    pub fn open_bytes(&mut self, bytes: &[u8]) -> Result<usize, String> {
        self.clear_error();
        if bytes.is_empty() || bytes.len() > MAX_WASM_DOCUMENT_BYTES {
            let msg = format!(
                "document size {} violates 1..={} byte bound",
                bytes.len(),
                MAX_WASM_DOCUMENT_BYTES
            );
            self.set_error(&msg);
            return Err(msg);
        }
        let budget = SecurityBudget::strict_default();
        let mut ed = Editor::open_bytes_with_budget(bytes, &budget).map_err(|e| {
            let s = e.to_string();
            self.set_error(&s);
            s
        })?;
        self.apply_font_registry(&mut ed);
        let (scene, _) = ed.layout(Dpi::Css96).map_err(|e| {
            let s = e.to_string();
            self.set_error(&s);
            s
        })?;
        let count = scene.pages.len().max(1);
        self.editor = Some(ed);
        self.viewport = WasmIncrementalViewport::new(96);
        self.revision += 1;
        self.dirty = false;
        Ok(count)
    }

    pub fn create_blank(&mut self) -> Result<usize, String> {
        self.clear_error();
        let mut ed = DocumentBuilder::a4_korean()
            .paragraph("")
            .build_editor()
            .map_err(|e| {
                let s = e.to_string();
                self.set_error(&s);
                s
            })?;
        self.apply_font_registry(&mut ed);
        self.editor = Some(ed);
        self.viewport = WasmIncrementalViewport::new(96);
        self.revision += 1;
        self.dirty = false;
        Ok(1)
    }

    pub fn page_count(&mut self) -> Result<usize, String> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            let msg = "no document open".to_string();
            self.set_error(&msg);
            return Err(msg);
        };
        let (scene, _) = ed.layout(Dpi::Css96).map_err(|e| {
            let s = e.to_string();
            self.set_error(&s);
            s
        })?;
        Ok(scene.pages.len())
    }

    pub fn render_page_rgba(&mut self, page_idx: usize, dpi: u32) -> Result<(u32, u32), String> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            let msg = "no document open".to_string();
            self.set_error(&msg);
            return Err(msg);
        };
        let dpi_enum = map_dpi(dpi);
        let (img, _) = ed.render_page_rgba(page_idx, dpi_enum).map_err(|e| {
            let s = e.to_string();
            self.set_error(&s);
            s
        })?;
        self.last_rgba_w = img.width;
        self.last_rgba_h = img.height;
        self.last_rgba = img.rgba;
        Ok((self.last_rgba_w, self.last_rgba_h))
    }

    pub fn render_pgxw(&mut self, page_idx: usize, dpi: u32) -> Result<usize, String> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            let msg = "no document open".to_string();
            self.set_error(&msg);
            return Err(msg);
        };
        let dpi_enum = map_dpi(dpi);
        let (scene, _) = ed.layout(dpi_enum).map_err(|e| {
            let s = e.to_string();
            self.set_error(&s);
            s
        })?;
        let Some(page) = scene.pages.get(page_idx) else {
            let msg = format!("page {} out of range ({})", page_idx, scene.pages.len());
            self.set_error(&msg);
            return Err(msg);
        };
        let frame = compile_full_page_wasm_commands(page, dpi.clamp(36, 300));
        self.last_out = frame.bytes;
        Ok(self.last_out.len())
    }

    pub fn edit_replace_utf16(&mut self, start: u32, end: u32, text: &str) -> Result<(), String> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            let msg = "no document open".to_string();
            self.set_error(&msg);
            return Err(msg);
        };
        ed.session
            .replace_text_utf16(Utf16Offset(start), Utf16Offset(end), text, "wasm_edit")
            .map_err(|e| {
                let s = e.to_string();
                self.set_error(&s);
                s
            })?;
        self.revision += 1;
        self.dirty = true;
        Ok(())
    }

    pub fn undo(&mut self) -> Result<(), String> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            let msg = "no document open".to_string();
            self.set_error(&msg);
            return Err(msg);
        };
        ed.undo().map_err(|e| {
            let s = e.to_string();
            self.set_error(&s);
            s
        })?;
        self.revision += 1;
        self.dirty = true;
        Ok(())
    }

    pub fn redo(&mut self) -> Result<(), String> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            let msg = "no document open".to_string();
            self.set_error(&msg);
            return Err(msg);
        };
        ed.redo().map_err(|e| {
            let s = e.to_string();
            self.set_error(&s);
            s
        })?;
        self.revision += 1;
        self.dirty = true;
        Ok(())
    }

    pub fn export_pdf(&mut self) -> Result<usize, String> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            let msg = "no document open".to_string();
            self.set_error(&msg);
            return Err(msg);
        };
        let (pdf, _, _) = ed.export_pdf_bytes(Some("PGX2 WASM Export")).map_err(|e| {
            let s = e.to_string();
            self.set_error(&s);
            s
        })?;
        self.last_out = pdf;
        Ok(self.last_out.len())
    }

    pub fn save_pages(&mut self) -> Result<usize, String> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            let msg = "no document open".to_string();
            self.set_error(&msg);
            return Err(msg);
        };
        let bytes = ed.flush_and_save_pages_bytes().map_err(|e| {
            let s = e.to_string();
            self.set_error(&s);
            s
        })?;
        self.last_out = bytes;
        self.dirty = false;
        Ok(self.last_out.len())
    }

    pub fn export_docx(&mut self) -> Result<usize, String> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            let msg = "no document open".to_string();
            self.set_error(&msg);
            return Err(msg);
        };
        let (docx, _) = ed.export_docx_bytes(Some("PGX2 Export")).map_err(|e| {
            let s = e.to_string();
            self.set_error(&s);
            s
        })?;
        self.last_out = docx;
        Ok(self.last_out.len())
    }

    pub fn export_html(&mut self) -> Result<usize, String> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            let msg = "no document open".to_string();
            self.set_error(&msg);
            return Err(msg);
        };
        let (html, _) = ed.export_html5(Some("PGX2 Export")).map_err(|e| {
            let s = e.to_string();
            self.set_error(&s);
            s
        })?;
        self.last_out = html.into_bytes();
        Ok(self.last_out.len())
    }

    pub fn get_state_json(&mut self) -> Result<usize, String> {
        self.clear_error();
        let (page_count, char_count, can_undo, can_redo) = if let Some(ed) = self.editor.as_mut() {
            let pc = ed
                .layout(Dpi::Css96)
                .map(|(s, _)| s.pages.len())
                .unwrap_or(0);
            let cc = ed.session.snapshot().text.encode_utf16().count();
            (
                pc,
                cc,
                ed.session.undo_depth() > 0,
                ed.session.redo_depth() > 0,
            )
        } else {
            (0, 0, false, false)
        };
        let json = format!(
            "{{\"dirty\":{},\"revision\":{},\"pageCount\":{},\"charCount\":{},\"canUndo\":{},\"canRedo\":{},\"fileName\":\"Document.pages\"}}",
            self.dirty, self.revision, page_count, char_count, can_undo, can_redo
        );
        self.last_out = json.into_bytes();
        Ok(self.last_out.len())
    }
}

/// Validates whether raw bytes represent a valid `.pages` (IWA or Pages '09) container.
pub fn verify_pages_bytes(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.len() > MAX_WASM_DOCUMENT_BYTES {
        return false;
    }
    let budget = SecurityBudget::strict_default();
    Editor::open_bytes_with_budget(bytes, &budget).is_ok()
}

fn map_dpi(dpi: u32) -> Dpi {
    match dpi {
        0..=84 => Dpi::Points72,
        85..=120 => Dpi::Css96,
        121..=220 => Dpi::Retina144,
        _ => Dpi::Print300,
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
    pub fn new() -> Self {
        Self {
            next_id: 1,
            sessions: BTreeMap::new(),
        }
    }

    pub fn create(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        self.sessions.insert(id, WasmDocSession::new());
        id
    }

    pub fn get(&self, id: u32) -> Option<&WasmDocSession> {
        self.sessions.get(&id)
    }

    pub fn get_mut(&mut self, id: u32) -> Option<&mut WasmDocSession> {
        self.sessions.get_mut(&id)
    }

    pub fn remove(&mut self, id: u32) -> bool {
        self.sessions.remove(&id).is_some()
    }
}
