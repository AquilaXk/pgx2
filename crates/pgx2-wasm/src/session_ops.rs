#![forbid(unsafe_code)]

//! Extended `WasmDocSession` operations for multi-page layout metadata, direct canvas
//! hit-testing, selection geometry, IME composition, search, encrypted `.iwpv2` I/O,
//! cross-format import/export, and Format/Document inspector mutations.

use crate::json_util::{escape_json_str, parse_hex_color, parse_json, JsonValue};
use crate::session::{
    compute_line_caret_dx_pt, map_dpi, WasmDocSession, WasmSessionError, MAX_WASM_DOCUMENT_BYTES,
};
use crate::WasmIncrementalViewport;
use pgx2::{Dpi, Editor, Utf16Offset};
use pgx2_contracts::SecurityBudget;
use pgx2_edit::{splice_style_run, EditorSession, ImeComposition};
use pgx2_layout::{FacingSpreadSlot, FpPt, HitTarget, SpreadLayoutPlan};
use pgx2_model::{
    build_paragraph_style_rich, slice_utf16_range, CellAlign, CellValue, CharacterStyleSummary,
    ColumnLayoutSpec, DocumentMode, PageParity, TableCell, TextAlignment, TocScope,
    MSG_TP_DOCUMENT,
};
use pgx2_wire::ObjectId;

impl WasmDocSession {
    fn finish_loaded_editor(&mut self, mut ed: Editor) -> Result<usize, WasmSessionError> {
        self.apply_font_registry(&mut ed);
        let (scene, _) = ed
            .layout(Dpi::Css96)
            .map_err(|e| self.fail(WasmSessionError::Engine(e.to_string())))?;
        let count = scene.pages.len().max(1);
        self.editor = Some(ed);
        self.viewport = WasmIncrementalViewport::new(96);
        self.caret_utf16 = 0;
        self.ime_range = None;
        self.revision += 1;
        self.dirty = false;
        Ok(count)
    }

    fn validate_bytes_bound(&mut self, bytes: &[u8]) -> Result<(), WasmSessionError> {
        if bytes.is_empty() || bytes.len() > MAX_WASM_DOCUMENT_BYTES {
            return Err(self.fail(WasmSessionError::DocumentSizeOutOfBounds {
                actual: bytes.len(),
                max: MAX_WASM_DOCUMENT_BYTES,
            }));
        }
        Ok(())
    }

    /// Returns per-page pt dimensions, margins, parity, and facing-spread slots as JSON.
    pub fn get_pages_layout_json(&mut self) -> Result<usize, WasmSessionError> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            return Err(self.fail(WasmSessionError::NoDocumentOpen));
        };
        let setup = ed.session_mut().doc.page_setup().unwrap_or_default();
        let (scene, _) = match ed.layout(Dpi::Css96) {
            Ok(v) => v,
            Err(e) => return Err(self.fail(WasmSessionError::Engine(e.to_string()))),
        };
        let spread = SpreadLayoutPlan::build(scene.pages.len(), &scene.facing_pages);
        let mode_str = match scene.document_mode {
            DocumentMode::WordProcessing => "word_processing",
            DocumentMode::PageLayout => "page_layout_canvas",
            _ => "word_processing",
        };
        let mut json = format!(
            "{{\"pageCount\":{},\"documentMode\":\"{}\",\"facingPages\":{},\"spreadSlots\":[",
            scene.pages.len(),
            mode_str,
            scene.facing_pages.enabled
        );
        for (idx, slot) in spread.slots.iter().enumerate() {
            if idx > 0 {
                json.push(',');
            }
            match *slot {
                FacingSpreadSlot::SoloRectoRight { page_index } => {
                    json.push_str(&format!(
                        "{{\"kind\":\"solo_right\",\"leftPage\":null,\"rightPage\":{}}}",
                        page_index
                    ));
                }
                FacingSpreadSlot::SoloVersoLeft { page_index } => {
                    json.push_str(&format!(
                        "{{\"kind\":\"solo_left\",\"leftPage\":{},\"rightPage\":null}}",
                        page_index
                    ));
                }
                FacingSpreadSlot::FacingPair {
                    verso_left_page,
                    recto_right_page,
                } => {
                    json.push_str(&format!(
                        "{{\"kind\":\"pair\",\"leftPage\":{},\"rightPage\":{}}}",
                        verso_left_page, recto_right_page
                    ));
                }
            }
        }
        json.push_str("],\"pages\":[");
        for (idx, page) in scene.pages.iter().enumerate() {
            if idx > 0 {
                json.push(',');
            }
            let parity_str = match page.master_info.as_ref().map(|m| m.parity) {
                Some(PageParity::VersoEven) => "verso",
                _ => "recto",
            };
            let bg_json = match page.canvas_background_hex.as_deref() {
                Some(hex) => format!("\"{}\"", escape_json_str(hex)),
                None => "null".to_string(),
            };
            json.push_str(&format!(
                "{{\"pageIndex\":{},\"pageNumber\":{},\"widthPt\":{:.2},\"heightPt\":{:.2},\"leftMarginPt\":{:.2},\"rightMarginPt\":{:.2},\"topMarginPt\":{:.2},\"bottomMarginPt\":{:.2},\"headerY\":{:.2},\"footerY\":{:.2},\"parity\":\"{}\",\"backgroundHex\":{}}}",
                idx,
                page.page_number,
                page.width.to_f32(),
                page.height.to_f32(),
                page.left_margin.to_f32(),
                page.right_margin.to_f32(),
                setup.top_margin_pt,
                setup.bottom_margin_pt,
                page.header_y.to_f32(),
                page.footer_y.to_f32(),
                parity_str,
                bg_json
            ));
        }
        json.push_str("]}");
        self.last_out = json.into_bytes();
        Ok(self.last_out.len())
    }

    /// Hit-tests a page point `(x_pt, y_pt)` and writes the resolved target JSON into `last_out`.
    pub fn hit_test_json(
        &mut self,
        page_idx: usize,
        x_pt: f32,
        y_pt: f32,
    ) -> Result<usize, WasmSessionError> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            return Err(self.fail(WasmSessionError::NoDocumentOpen));
        };
        let (scene, _) = match ed.layout(Dpi::Css96) {
            Ok(v) => v,
            Err(e) => return Err(self.fail(WasmSessionError::Engine(e.to_string()))),
        };
        let Some(page) = scene.pages.get(page_idx) else {
            return Err(self.fail(WasmSessionError::PageOutOfRange {
                requested: page_idx,
                total: scene.pages.len(),
            }));
        };
        let fp_x = FpPt::from_f32(x_pt);
        let fp_y = FpPt::from_f32(y_pt);

        if let Some(target) = scene.hit_test_target(page_idx, fp_x, fp_y) {
            match target {
                HitTarget::TocEntry {
                    toc_id,
                    entry_index,
                    target_page_index,
                } => {
                    let json = format!(
                        "{{\"kind\":\"tocEntry\",\"pageIndex\":{},\"tocId\":{},\"entryIndex\":{},\"targetPageIndex\":{},\"utf16Offset\":{}}}",
                        page_idx, toc_id.0, entry_index, target_page_index, self.caret_utf16
                    );
                    self.last_out = json.into_bytes();
                    return Ok(self.last_out.len());
                }
                HitTarget::FloatingShape {
                    shape_id,
                    utf16_offset,
                } => {
                    let json = format!(
                        "{{\"kind\":\"floatingShape\",\"pageIndex\":{},\"shapeId\":{},\"utf16Offset\":{}}}",
                        page_idx, shape_id.0, utf16_offset
                    );
                    self.last_out = json.into_bytes();
                    return Ok(self.last_out.len());
                }
                HitTarget::LinkedFrame {
                    thread_id,
                    frame_id,
                    utf16_offset,
                } => {
                    let json = format!(
                        "{{\"kind\":\"linkedFrame\",\"pageIndex\":{},\"threadId\":{},\"frameId\":{},\"utf16Offset\":{}}}",
                        page_idx, thread_id, frame_id.0, utf16_offset
                    );
                    self.last_out = json.into_bytes();
                    return Ok(self.last_out.len());
                }
                HitTarget::Body { .. } => {
                    let exact = scene
                        .hit_test_glyph_utf16(page_idx, fp_x, fp_y)
                        .unwrap_or_else(|| resolve_nearest_line_utf16(page, x_pt, y_pt));
                    let json = format!(
                        "{{\"kind\":\"body\",\"pageIndex\":{},\"utf16Offset\":{}}}",
                        page_idx, exact
                    );
                    self.last_out = json.into_bytes();
                    return Ok(self.last_out.len());
                }
                _ => {}
            }
        }

        if let Some(draw_hit) = scene.hit_test_drawable(page_idx, fp_x, fp_y) {
            let json = format!(
                "{{\"kind\":\"drawable\",\"pageIndex\":{},\"drawableId\":{},\"utf16Offset\":{}}}",
                page_idx, draw_hit.drawable_id.0, self.caret_utf16
            );
            self.last_out = json.into_bytes();
            return Ok(self.last_out.len());
        }

        let fallback_u16 = resolve_nearest_line_utf16(page, x_pt, y_pt);
        let json = format!(
            "{{\"kind\":\"body\",\"pageIndex\":{},\"utf16Offset\":{}}}",
            page_idx, fallback_u16
        );
        self.last_out = json.into_bytes();
        Ok(self.last_out.len())
    }

    /// Computes multi-line selection highlight rectangles in CSS pixels at exact `dpi`.
    pub fn get_selection_rects_json(
        &mut self,
        start_u16: u32,
        end_u16: u32,
        dpi: u32,
    ) -> Result<usize, WasmSessionError> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            return Err(self.fail(WasmSessionError::NoDocumentOpen));
        };
        let dpi_enum = map_dpi(dpi);
        let exact_dpi = dpi_enum.ppi().max(36) as f32;
        let scale = exact_dpi / 72.0;
        let (scene, _) = match ed.layout(dpi_enum) {
            Ok(v) => v,
            Err(e) => return Err(self.fail(WasmSessionError::Engine(e.to_string()))),
        };
        let (sel_start, sel_end) = if start_u16 <= end_u16 {
            (start_u16, end_u16)
        } else {
            (end_u16, start_u16)
        };
        let mut rects_json = Vec::new();
        if sel_start < sel_end {
            for (p_idx, page) in scene.pages.iter().enumerate() {
                for line in &page.lines {
                    if line.utf16_end <= sel_start || line.utf16_start >= sel_end {
                        continue;
                    }
                    let lo = sel_start.max(line.utf16_start);
                    let hi = sel_end.min(line.utf16_end);
                    let dx0 = compute_line_caret_dx_pt(line, lo);
                    let dx1 = compute_line_caret_dx_pt(line, hi);
                    let x0 = (line.x.to_f32() + dx0) * scale;
                    let w = ((dx1 - dx0).max(4.0)) * scale;
                    let y0 = line.y.to_f32() * scale;
                    let h = line.height.to_f32().max(line.font_size.to_f32()).max(12.0) * scale;
                    rects_json.push(format!(
                        "{{\"pageIndex\":{},\"x\":{:.2},\"y\":{:.2},\"width\":{:.2},\"height\":{:.2}}}",
                        p_idx, x0, y0, w, h
                    ));
                }
            }
        }
        let json = format!(
            "{{\"startUtf16\":{},\"endUtf16\":{},\"rects\":[{}]}}",
            sel_start,
            sel_end,
            rects_json.join(",")
        );
        self.last_out = json.into_bytes();
        Ok(self.last_out.len())
    }

    /// Reads the UTF-16 range `[start_u16, end_u16)` from the active body text as UTF-8 bytes.
    pub fn read_utf16_range(
        &mut self,
        start_u16: u32,
        end_u16: u32,
    ) -> Result<usize, WasmSessionError> {
        self.clear_error();
        let Some(ed) = self.editor.as_ref() else {
            return Err(self.fail(WasmSessionError::NoDocumentOpen));
        };
        let (lo, hi) = if start_u16 <= end_u16 {
            (start_u16, end_u16)
        } else {
            (end_u16, start_u16)
        };
        let slice = slice_utf16_range(&ed.session().snapshot().text, lo, hi);
        self.last_out = slice.into_bytes();
        Ok(self.last_out.len())
    }

    /// Types coalesced characters at `offset` (merging rapid keystrokes into undo history).
    pub fn type_coalesced_utf16(
        &mut self,
        offset: u32,
        text: &str,
    ) -> Result<(), WasmSessionError> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            return Err(self.fail(WasmSessionError::NoDocumentOpen));
        };
        if let Err(e) = ed
            .session_mut()
            .type_char_coalesced(Utf16Offset(offset), text)
        {
            return Err(self.fail(WasmSessionError::Engine(e.to_string())));
        }
        self.caret_utf16 = offset.saturating_add(text.encode_utf16().count() as u32);
        self.revision += 1;
        self.dirty = true;
        Ok(())
    }

    /// Updates or commits an active Korean/CJK IME composition span in the session.
    pub fn set_ime_composition(
        &mut self,
        active: bool,
        start_u16: u32,
        end_u16: u32,
        text: &str,
    ) -> Result<u32, WasmSessionError> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            return Err(self.fail(WasmSessionError::NoDocumentOpen));
        };
        let total_u16 = ed.session().snapshot().text.encode_utf16().count() as u32;
        let (rep_start, rep_end) = if let Some((prev_s, prev_e)) = self.ime_range {
            (prev_s.min(total_u16), prev_e.min(total_u16))
        } else {
            let s = start_u16.min(total_u16);
            let e = end_u16.min(total_u16).max(s);
            (s, e)
        };
        if let Err(e) = ed.session_mut().replace_text_utf16(
            Utf16Offset(rep_start),
            Utf16Offset(rep_end),
            text,
            "ime_composition",
        ) {
            return Err(self.fail(WasmSessionError::Engine(e.to_string())));
        }
        let new_end = rep_start.saturating_add(text.encode_utf16().count() as u32);
        if active {
            self.ime_range = Some((rep_start, new_end));
            ed.session_mut().ime_composing = Some(ImeComposition::new(
                Utf16Offset(rep_start),
                Utf16Offset(new_end),
            ));
        } else {
            self.ime_range = None;
            ed.session_mut().ime_composing = None;
        }
        self.caret_utf16 = new_end;
        self.revision += 1;
        self.dirty = true;
        Ok(new_end)
    }

    /// Searches body text for `query` and writes match UTF-16 ranges and page indices into `last_out`.
    pub fn find_text_json(
        &mut self,
        query: &str,
        case_sensitive: bool,
    ) -> Result<usize, WasmSessionError> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            return Err(self.fail(WasmSessionError::NoDocumentOpen));
        };
        let text = ed.session().snapshot().text.clone();
        let (scene, _) = match ed.layout(Dpi::Css96) {
            Ok(v) => v,
            Err(e) => return Err(self.fail(WasmSessionError::Engine(e.to_string()))),
        };
        let mut matches_json = Vec::new();
        if !query.is_empty() {
            let chars: Vec<(usize, u32, char)> = {
                let mut v = Vec::new();
                let mut u16_pos = 0u32;
                for (b_idx, ch) in text.char_indices() {
                    v.push((b_idx, u16_pos, ch));
                    u16_pos = u16_pos.saturating_add(ch.len_utf16() as u32);
                }
                v
            };
            let q_chars: Vec<char> = if case_sensitive {
                query.chars().collect()
            } else {
                query.to_lowercase().chars().collect()
            };
            let q_len = q_chars.len();
            if q_len > 0 && chars.len() >= q_len {
                let mut i = 0usize;
                while i + q_len <= chars.len() && matches_json.len() < 512 {
                    let matched = (0..q_len).all(|k| {
                        let c = chars[i + k].2;
                        if case_sensitive {
                            c == q_chars[k]
                        } else {
                            c.to_lowercase().next() == Some(q_chars[k])
                        }
                    });
                    if matched {
                        let s_u16 = chars[i].1;
                        let last_ch = chars[i + q_len - 1];
                        let e_u16 = last_ch.1.saturating_add(last_ch.2.len_utf16() as u32);
                        let (page_idx, x_pt, y_pt, w_pt, h_pt) =
                            locate_match_rect(&scene, s_u16, e_u16);
                        let snippet_start = i.saturating_sub(12);
                        let snippet_end = (i + q_len + 12).min(chars.len());
                        let snippet: String = chars[snippet_start..snippet_end]
                            .iter()
                            .map(|(_, _, c)| *c)
                            .collect();
                        matches_json.push(format!(
                            "{{\"startUtf16\":{},\"endUtf16\":{},\"pageIndex\":{},\"xPt\":{:.2},\"yPt\":{:.2},\"widthPt\":{:.2},\"heightPt\":{:.2},\"preview\":\"{}\"}}",
                            s_u16,
                            e_u16,
                            page_idx,
                            x_pt,
                            y_pt,
                            w_pt,
                            h_pt,
                            escape_json_str(&snippet)
                        ));
                        i += q_len;
                    } else {
                        i += 1;
                    }
                }
            }
        }
        let json = format!(
            "{{\"query\":\"{}\",\"caseSensitive\":{},\"total\":{},\"matches\":[{}]}}",
            escape_json_str(query),
            case_sensitive,
            matches_json.len(),
            matches_json.join(",")
        );
        self.last_out = json.into_bytes();
        Ok(self.last_out.len())
    }

    /// Decrypts and opens a password-protected `.iwpv2` `.pages` archive.
    pub fn open_bytes_with_password(
        &mut self,
        bytes: &[u8],
        password: &str,
    ) -> Result<usize, WasmSessionError> {
        self.clear_error();
        self.validate_bytes_bound(bytes)?;
        let ed = Editor::open_bytes_with_password(bytes, password)
            .map_err(|e| self.fail(WasmSessionError::Engine(e.to_string())))?;
        self.finish_loaded_editor(ed)
    }

    /// Opens a `.template` archive with a freshly assigned document identifier.
    pub fn open_template_bytes(&mut self, bytes: &[u8]) -> Result<usize, WasmSessionError> {
        self.clear_error();
        self.validate_bytes_bound(bytes)?;
        let budget = SecurityBudget::strict_default();
        let ed = Editor::open_template_bytes(bytes, &budget)
            .map_err(|e| self.fail(WasmSessionError::Engine(e.to_string())))?;
        self.finish_loaded_editor(ed)
    }

    /// Encrypts and saves the active document as a password-protected `.iwpv2` `.pages` archive.
    pub fn save_encrypted_pages(
        &mut self,
        password: &str,
        password_hint: Option<&str>,
    ) -> Result<usize, WasmSessionError> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            return Err(self.fail(WasmSessionError::NoDocumentOpen));
        };
        let hint = password_hint.filter(|s| !s.is_empty());
        let bytes = match ed.save_encrypted_pages_bytes(password, hint) {
            Ok(b) => b,
            Err(e) => return Err(self.fail(WasmSessionError::Engine(e.to_string()))),
        };
        self.last_out = bytes;
        self.dirty = false;
        Ok(self.last_out.len())
    }

    /// Exports the active document as an EPUB 3 package into `last_out`.
    pub fn export_epub(&mut self) -> Result<usize, WasmSessionError> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            return Err(self.fail(WasmSessionError::NoDocumentOpen));
        };
        let (epub, _) = match ed.export_epub3_bytes(Some("PGX2 Export")) {
            Ok(v) => v,
            Err(e) => return Err(self.fail(WasmSessionError::Engine(e.to_string()))),
        };
        self.last_out = epub;
        Ok(self.last_out.len())
    }

    /// Exports the active document as UTF-8 Markdown into `last_out`.
    pub fn export_markdown(&mut self) -> Result<usize, WasmSessionError> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            return Err(self.fail(WasmSessionError::NoDocumentOpen));
        };
        let md = match ed.to_markdown() {
            Ok(v) => v,
            Err(e) => return Err(self.fail(WasmSessionError::Engine(e.to_string()))),
        };
        self.last_out = md.into_bytes();
        Ok(self.last_out.len())
    }

    /// Renders a single page as an encoded PNG image into `last_out`.
    pub fn export_png(&mut self, page_idx: usize, dpi: u32) -> Result<usize, WasmSessionError> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            return Err(self.fail(WasmSessionError::NoDocumentOpen));
        };
        let (png, _) = match ed.render_page_png_bytes(page_idx, map_dpi(dpi)) {
            Ok(v) => v,
            Err(e) => return Err(self.fail(WasmSessionError::Engine(e.to_string()))),
        };
        self.last_out = png;
        Ok(self.last_out.len())
    }

    /// Imports an OOXML `.docx` document into the session.
    pub fn import_docx(&mut self, bytes: &[u8]) -> Result<usize, WasmSessionError> {
        self.clear_error();
        self.validate_bytes_bound(bytes)?;
        let ed = Editor::import_docx_bytes(bytes)
            .map_err(|e| self.fail(WasmSessionError::Engine(e.to_string())))?;
        self.finish_loaded_editor(ed)
    }

    /// Imports an HTML5 document into the session.
    pub fn import_html(&mut self, html: &str) -> Result<usize, WasmSessionError> {
        self.clear_error();
        self.validate_bytes_bound(html.as_bytes())?;
        let ed = Editor::import_html5(html)
            .map_err(|e| self.fail(WasmSessionError::Engine(e.to_string())))?;
        self.finish_loaded_editor(ed)
    }

    /// Imports an EPUB 3 document into the session.
    pub fn import_epub(&mut self, bytes: &[u8]) -> Result<usize, WasmSessionError> {
        self.clear_error();
        self.validate_bytes_bound(bytes)?;
        let ed = Editor::import_epub3_bytes(bytes)
            .map_err(|e| self.fail(WasmSessionError::Engine(e.to_string())))?;
        self.finish_loaded_editor(ed)
    }

    /// Serializes comprehensive document metadata for Format & Document inspectors into `last_out`.
    pub fn get_document_metadata_json(&mut self) -> Result<usize, WasmSessionError> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            return Err(self.fail(WasmSessionError::NoDocumentOpen));
        };
        let _ = ed.session_mut().flush_to_document();
        let setup = ed.session_mut().doc.page_setup().unwrap_or_default();
        let mode = ed
            .session_mut()
            .doc
            .document_mode()
            .unwrap_or(DocumentMode::WordProcessing);
        let facing = ed.session_mut().doc.facing_pages_spec().unwrap_or_default();
        let text = ed.session().snapshot().text.clone();
        let words = text.split_whitespace().count();
        let paragraphs = text.split('\n').count();
        let chars_u16 = text.encode_utf16().count();
        let para_styles = ed.session_mut().doc.paragraph_styles().unwrap_or_default();
        let tables = ed.session_mut().doc.tables().unwrap_or_default();
        let charts_count = ed.session_mut().doc.charts().map(|v| v.len()).unwrap_or(0);
        let eq_count = ed
            .session_mut()
            .doc
            .equations()
            .map(|v| v.len())
            .unwrap_or(0);
        let footnotes = ed.session_mut().doc.footnotes().unwrap_or_default();
        let comments = ed.session_mut().doc.comments().unwrap_or_default();
        let tracked = ed.session_mut().doc.tracked_changes().unwrap_or_default();
        let drawables_count = ed
            .session_mut()
            .doc
            .combined_drawable_scene()
            .map(|d| d.nodes.len())
            .unwrap_or(0);
        let (scene, _) = match ed.layout(Dpi::Css96) {
            Ok(v) => v,
            Err(e) => return Err(self.fail(WasmSessionError::Engine(e.to_string()))),
        };
        let mode_str = match mode {
            DocumentMode::WordProcessing => "word_processing",
            DocumentMode::PageLayout => "page_layout_canvas",
            _ => "word_processing",
        };
        let fonts_json: Vec<String> = self
            .registered_fonts
            .iter()
            .map(|f| format!("\"{}\"", escape_json_str(f)))
            .collect();
        let styles_json: Vec<String> = para_styles
            .iter()
            .filter(|s| !s.is_variation)
            .take(32)
            .map(|s| {
                format!(
                    "{{\"id\":{},\"name\":\"{}\",\"fontSizePt\":{:.1},\"bold\":{},\"headingLevel\":{}}}",
                    s.id.0,
                    escape_json_str(&s.name),
                    s.font_size_pt,
                    s.bold_heading,
                    s.heading_level
                        .map(|h| h.to_string())
                        .unwrap_or_else(|| "null".to_string())
                )
            })
            .collect();
        let tables_json: Vec<String> = tables
            .iter()
            .enumerate()
            .map(|(ti, t)| {
                let mut cells_out = Vec::new();
                let max_r = t.rows.min(16);
                let max_c = t.cols.min(12);
                for r in 0..max_r {
                    for c in 0..max_c {
                        let val = t.get_cell(r, c).value.display_text();
                        if !val.is_empty() {
                            cells_out.push(format!(
                                "{{\"row\":{},\"col\":{},\"value\":\"{}\"}}",
                                r,
                                c,
                                escape_json_str(&val)
                            ));
                        }
                    }
                }
                format!(
                    "{{\"index\":{},\"name\":\"{}\",\"rows\":{},\"cols\":{},\"headerRows\":{},\"cells\":[{}]}}",
                    ti,
                    escape_json_str(&t.name),
                    t.rows,
                    t.cols,
                    t.header_rows,
                    cells_out.join(",")
                )
            })
            .collect();
        let toc_json: Vec<String> = scene
            .toc_entries
            .iter()
            .map(|e| {
                format!(
                    "{{\"title\":\"{}\",\"level\":{},\"targetPageIndex\":{},\"pageLabel\":\"{}\"}}",
                    escape_json_str(&e.display_title),
                    e.heading_level,
                    e.target_page_index,
                    escape_json_str(&e.formatted_page_label)
                )
            })
            .collect();
        let fn_json: Vec<String> = footnotes
            .iter()
            .map(|f| {
                format!(
                    "{{\"number\":{},\"anchorUtf16\":{},\"text\":\"{}\"}}",
                    f.number,
                    f.anchor_utf16,
                    escape_json_str(&f.text)
                )
            })
            .collect();
        let cm_json: Vec<String> = comments
            .iter()
            .map(|c| {
                format!(
                    "{{\"startUtf16\":{},\"endUtf16\":{},\"author\":\"{}\",\"text\":\"{}\"}}",
                    c.utf16_start,
                    c.utf16_end,
                    escape_json_str(c.author_name.as_deref().unwrap_or("")),
                    escape_json_str(&c.comment_text)
                )
            })
            .collect();
        let tc_json: Vec<String> = tracked
            .iter()
            .map(|t| {
                format!(
                    "{{\"kind\":\"{:?}\",\"startUtf16\":{},\"endUtf16\":{},\"text\":\"{}\"}}",
                    t.kind,
                    t.utf16_start,
                    t.utf16_end,
                    escape_json_str(&t.text)
                )
            })
            .collect();

        let json = format!(
            "{{\"engineVersion\":\"{}\",\"documentMode\":\"{}\",\"facingPages\":{},\"pageSetup\":{{\"pageWidthPt\":{:.2},\"pageHeightPt\":{:.2},\"leftMarginPt\":{:.2},\"rightMarginPt\":{:.2},\"topMarginPt\":{:.2},\"bottomMarginPt\":{:.2},\"headerMarginPt\":{:.2},\"footerMarginPt\":{:.2},\"paperId\":\"{}\",\"headerText\":\"{}\",\"footerText\":\"{}\"}},\"counts\":{{\"pages\":{},\"paragraphs\":{},\"words\":{},\"charsUtf16\":{},\"tables\":{},\"charts\":{},\"equations\":{},\"footnotes\":{},\"comments\":{},\"trackedChanges\":{},\"drawables\":{},\"tocEntries\":{}}},\"registeredFonts\":[{}],\"paragraphStyles\":[{}],\"tables\":[{}],\"tocEntries\":[{}],\"footnotes\":[{}],\"comments\":[{}],\"trackedChanges\":[{}]}}",
            env!("CARGO_PKG_VERSION"),
            mode_str,
            facing.enabled,
            setup.page_width_pt,
            setup.page_height_pt,
            setup.left_margin_pt,
            setup.right_margin_pt,
            setup.top_margin_pt,
            setup.bottom_margin_pt,
            setup.header_margin_pt,
            setup.footer_margin_pt,
            escape_json_str(&setup.paper_id),
            escape_json_str(&setup.header_text),
            escape_json_str(&setup.footer_text),
            scene.pages.len(),
            paragraphs,
            words,
            chars_u16,
            tables.len(),
            charts_count,
            eq_count,
            footnotes.len(),
            comments.len(),
            tracked.len(),
            drawables_count,
            scene.toc_entries.len(),
            fonts_json.join(","),
            styles_json.join(","),
            tables_json.join(","),
            toc_json.join(","),
            fn_json.join(","),
            cm_json.join(","),
            tc_json.join(",")
        );
        self.last_out = json.into_bytes();
        Ok(self.last_out.len())
    }

    /// Reads the active character and paragraph style at `[start_u16, end_u16)` into `last_out`.
    pub fn get_selection_style_json(
        &mut self,
        start_u16: u32,
        _end_u16: u32,
    ) -> Result<usize, WasmSessionError> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            return Err(self.fail(WasmSessionError::NoDocumentOpen));
        };
        let snap = ed.session().snapshot().clone();
        let p_styles = ed.session_mut().doc.paragraph_styles().unwrap_or_default();
        let c_styles = ed.session_mut().doc.character_styles().unwrap_or_default();

        let p_id = snap
            .para_runs
            .iter()
            .rev()
            .find(|r| r.utf16_index <= start_u16 && r.style_id.is_some())
            .and_then(|r| r.style_id);
        let c_id = snap
            .char_runs
            .iter()
            .rev()
            .find(|r| r.utf16_index <= start_u16)
            .and_then(|r| r.style_id);

        let p_info = p_id.and_then(|id| p_styles.iter().find(|s| s.id == id));
        let c_info = c_id.and_then(|id| c_styles.get(&id));

        let font_family = c_info
            .and_then(|c| c.font_family.as_deref())
            .or_else(|| p_info.map(|p| p.font_family.as_str()))
            .filter(|s| !s.is_empty())
            .unwrap_or("Carlito");
        let font_size_pt = c_info
            .and_then(|c| c.font_size_pt)
            .or_else(|| p_info.map(|p| p.font_size_pt))
            .unwrap_or(11.0);
        let bold = c_info
            .map(|c| c.bold_explicit.unwrap_or(c.bold))
            .unwrap_or_else(|| p_info.map(|p| p.bold_heading).unwrap_or(false));
        let italic = c_info
            .map(|c| c.italic_explicit.unwrap_or(c.italic))
            .unwrap_or_else(|| p_info.map(|p| p.italic).unwrap_or(false));
        let underline = c_info.map(|c| c.underline).unwrap_or(false);
        let strikethru = c_info.map(|c| c.strikethru).unwrap_or(false);
        let color_hex = c_info
            .and_then(|c| c.color)
            .or_else(|| p_info.and_then(|p| p.text_color))
            .map(|c| c.to_css_hex())
            .unwrap_or_else(|| "#1f2328".to_string());
        let bg_hex = c_info
            .and_then(|c| c.background_color)
            .map(|c| format!("\"{}\"", c.to_css_hex()))
            .unwrap_or_else(|| "null".to_string());
        let align_str = match p_info.map(|p| p.alignment).unwrap_or(TextAlignment::Left) {
            TextAlignment::Right => "right",
            TextAlignment::Center => "center",
            TextAlignment::Justified => "justified",
            _ => "left",
        };
        let space_before = p_info.map(|p| p.space_before_pt).unwrap_or(0.0);
        let space_after = p_info.map(|p| p.space_after_pt).unwrap_or(6.0);
        let line_spacing = p_info.and_then(|p| p.line_spacing_multiple).unwrap_or(1.15);
        let left_indent = p_info.map(|p| p.left_indent_pt).unwrap_or(0.0);
        let first_indent = p_info.map(|p| p.first_line_indent_pt).unwrap_or(0.0);
        let style_name = p_info.map(|p| p.name.as_str()).unwrap_or("Body");

        let json = format!(
            "{{\"fontFamily\":\"{}\",\"fontSizePt\":{:.1},\"bold\":{},\"italic\":{},\"underline\":{},\"strikethru\":{},\"colorHex\":\"{}\",\"backgroundHex\":{},\"alignment\":\"{}\",\"spaceBeforePt\":{:.1},\"spaceAfterPt\":{:.1},\"lineSpacing\":{:.2},\"leftIndentPt\":{:.1},\"firstLineIndentPt\":{:.1},\"paragraphStyleName\":\"{}\"}}",
            escape_json_str(font_family),
            font_size_pt,
            bold,
            italic,
            underline,
            strikethru,
            escape_json_str(&color_hex),
            bg_hex,
            align_str,
            space_before,
            space_after,
            line_spacing,
            left_indent,
            first_indent,
            escape_json_str(style_name)
        );
        self.last_out = json.into_bytes();
        Ok(self.last_out.len())
    }

    /// Applies character formatting from a JSON payload over `[startUtf16, endUtf16)`.
    pub fn apply_character_style_json(&mut self, raw_json: &str) -> Result<(), WasmSessionError> {
        self.clear_error();
        let val =
            parse_json(raw_json).map_err(|e| self.fail(WasmSessionError::InvalidEditPayload(e)))?;
        let obj = val.as_object().ok_or_else(|| {
            self.fail(WasmSessionError::InvalidEditPayload(
                "expected object".to_string(),
            ))
        })?;
        let start = obj
            .get("startUtf16")
            .and_then(JsonValue::as_u32)
            .unwrap_or(0);
        let end = obj
            .get("endUtf16")
            .and_then(JsonValue::as_u32)
            .unwrap_or(start);

        let mut spec = CharacterStyleSummary::default();
        if let Some(b) = obj.get("bold").and_then(JsonValue::as_bool) {
            spec.bold = b;
            spec.bold_explicit = Some(b);
        }
        if let Some(i) = obj.get("italic").and_then(JsonValue::as_bool) {
            spec.italic = i;
            spec.italic_explicit = Some(i);
        }
        if let Some(u) = obj.get("underline").and_then(JsonValue::as_bool) {
            spec.underline = u;
        }
        if let Some(s) = obj.get("strikethru").and_then(JsonValue::as_bool) {
            spec.strikethru = s;
        }
        if let Some(sup) = obj.get("superscript").and_then(JsonValue::as_bool) {
            spec.superscript = sup;
        }
        if let Some(sub) = obj.get("subscript").and_then(JsonValue::as_bool) {
            spec.subscript = sub;
        }
        if let Some(m) = obj.get("monospace").and_then(JsonValue::as_bool) {
            spec.monospace = m;
        }
        if let Some(sz) = obj.get("fontSizePt").and_then(JsonValue::as_f64) {
            spec.font_size_pt = Some((sz as f32).clamp(6.0, 144.0));
        }
        if let Some(fam) = obj.get("fontFamily").and_then(JsonValue::as_str) {
            if !fam.trim().is_empty() {
                spec.font_family = Some(fam.trim().to_string());
            }
        }
        if let Some(hx) = obj.get("colorHex").and_then(JsonValue::as_str) {
            spec.color = parse_hex_color(hx);
        }
        if let Some(hx) = obj.get("backgroundHex").and_then(JsonValue::as_str) {
            spec.background_color = parse_hex_color(hx);
        }

        let Some(ed) = self.editor.as_mut() else {
            return Err(self.fail(WasmSessionError::NoDocumentOpen));
        };
        let total = ed.session().snapshot().text.encode_utf16().count() as u32;
        let lo = start.min(total);
        let hi = end.min(total);
        if lo >= hi {
            return Err(self.fail(WasmSessionError::InvalidEditPayload(
                "character style requires non-empty range startUtf16 < endUtf16".to_string(),
            )));
        }
        if let Err(e) =
            ed.session_mut()
                .apply_character_style(Utf16Offset(lo), Utf16Offset(hi), spec)
        {
            return Err(self.fail(WasmSessionError::Engine(e.to_string())));
        }
        self.invalidate_raster_cache();
        self.revision += 1;
        self.dirty = true;
        Ok(())
    }

    /// Applies paragraph style properties (alignment, spacing, indents, columns, heading/style).
    pub fn set_paragraph_style_json(&mut self, raw_json: &str) -> Result<(), WasmSessionError> {
        self.clear_error();
        let val =
            parse_json(raw_json).map_err(|e| self.fail(WasmSessionError::InvalidEditPayload(e)))?;
        let obj = val.as_object().ok_or_else(|| {
            self.fail(WasmSessionError::InvalidEditPayload(
                "expected object".to_string(),
            ))
        })?;
        let offset = obj
            .get("utf16Offset")
            .and_then(JsonValue::as_u32)
            .unwrap_or(self.caret_utf16);
        let alignment_opt = obj.get("alignment").and_then(JsonValue::as_str).map(|s| {
            match s.to_ascii_lowercase().as_str() {
                "right" => TextAlignment::Right,
                "center" => TextAlignment::Center,
                "justified" | "justify" => TextAlignment::Justified,
                _ => TextAlignment::Left,
            }
        });
        let space_before_opt = obj.get("spaceBeforePt").and_then(JsonValue::as_f64);
        let space_after_opt = obj.get("spaceAfterPt").and_then(JsonValue::as_f64);
        let line_spacing_opt = obj.get("lineSpacing").and_then(JsonValue::as_f64);
        let left_indent_opt = obj.get("leftIndentPt").and_then(JsonValue::as_f64);
        let first_indent_opt = obj.get("firstLineIndentPt").and_then(JsonValue::as_f64);
        let font_size_opt = obj.get("fontSizePt").and_then(JsonValue::as_f64);
        let bold_opt = obj.get("bold").and_then(JsonValue::as_bool);
        let italic_opt = obj.get("italic").and_then(JsonValue::as_bool);
        let font_family_opt = obj.get("fontFamily").and_then(JsonValue::as_str);
        let columns_opt = obj.get("columns").and_then(JsonValue::as_u32);
        let column_gap_pt = obj
            .get("columnGapPt")
            .and_then(JsonValue::as_f64)
            .unwrap_or(18.0) as f32;
        let show_column_rule = obj
            .get("showColumnRule")
            .and_then(JsonValue::as_bool)
            .unwrap_or(false);
        let has_rich = space_before_opt.is_some()
            || space_after_opt.is_some()
            || line_spacing_opt.is_some()
            || left_indent_opt.is_some()
            || first_indent_opt.is_some()
            || font_size_opt.is_some()
            || bold_opt.is_some()
            || italic_opt.is_some()
            || font_family_opt.is_some();

        let Some(ed) = self.editor.as_mut() else {
            return Err(self.fail(WasmSessionError::NoDocumentOpen));
        };
        let total = ed.session().snapshot().text.encode_utf16().count() as u32;
        let clamped_off = offset.min(total);

        if let Some(cols) = columns_opt {
            let spec = ColumnLayoutSpec::equal(cols.clamp(1, 6), column_gap_pt.clamp(4.0, 72.0));
            if let Err(e) = ed.session_mut().set_column_layout_range(
                Utf16Offset(0),
                Utf16Offset(total),
                spec,
                true,
                show_column_rule,
            ) {
                return Err(self.fail(WasmSessionError::Engine(e.to_string())));
            }
        }

        if let Some(align) = alignment_opt {
            if !has_rich {
                if let Err(e) = ed
                    .session_mut()
                    .set_paragraph_alignment(Utf16Offset(clamped_off), align)
                {
                    return Err(self.fail(WasmSessionError::Engine(e.to_string())));
                }
                self.invalidate_raster_cache();
                self.revision += 1;
                self.dirty = true;
                return Ok(());
            }
        }

        if has_rich {
            if let Err(e) = ed.session_mut().flush_to_document() {
                return Err(self.fail(WasmSessionError::Engine(e.to_string())));
            }
            let mut snap = match ed.session().doc.read_body_snapshot() {
                Ok(v) => v,
                Err(e) => return Err(self.fail(WasmSessionError::Engine(e.to_string()))),
            };
            let p_idx = ed
                .session()
                .paragraph_spans()
                .paragraph_at_utf16(clamped_off);
            let (p_start, p_len) = ed
                .session()
                .paragraph_spans()
                .unpack(p_idx)
                .unwrap_or((0, total));
            let p_end = (p_start.saturating_add(p_len).saturating_add(1)).min(total);
            let base_id = snap
                .para_runs
                .iter()
                .rev()
                .find(|r| r.utf16_index <= p_start && r.style_id.is_some())
                .and_then(|r| r.style_id)
                .unwrap_or(ObjectId(101));
            let p_styles = ed.session_mut().doc.paragraph_styles().unwrap_or_default();
            let base = p_styles.iter().find(|s| s.id == base_id);

            let new_id = match ed.session_mut().doc.allocate_object_id() {
                Ok(v) => v,
                Err(e) => return Err(self.fail(WasmSessionError::Engine(e.to_string()))),
            };
            let ss_id = ed.session().doc.stylesheet_id;
            let obj_style = build_paragraph_style_rich(
                new_id,
                ss_id,
                "Inspector Paragraph Variation",
                "",
                Some(base_id),
                true,
                alignment_opt
                    .unwrap_or_else(|| base.map(|b| b.alignment).unwrap_or(TextAlignment::Left)),
                base.map(|b| b.keep_with_next).unwrap_or(false),
                base.map(|b| b.page_break_before).unwrap_or(false),
                base.map(|b| b.is_callout).unwrap_or(false),
                first_indent_opt
                    .map(|v| (v as f32).clamp(0.0, 200.0))
                    .unwrap_or_else(|| base.map(|b| b.first_line_indent_pt).unwrap_or(0.0)),
                left_indent_opt
                    .map(|v| (v as f32).clamp(0.0, 200.0))
                    .unwrap_or_else(|| base.map(|b| b.left_indent_pt).unwrap_or(0.0)),
                space_before_opt
                    .map(|v| (v as f32).clamp(0.0, 144.0))
                    .unwrap_or_else(|| base.map(|b| b.space_before_pt).unwrap_or(0.0)),
                space_after_opt
                    .map(|v| (v as f32).clamp(0.0, 144.0))
                    .unwrap_or_else(|| base.map(|b| b.space_after_pt).unwrap_or(6.0)),
                font_size_opt
                    .map(|v| (v as f32).clamp(6.0, 144.0))
                    .unwrap_or_else(|| base.map(|b| b.font_size_pt).unwrap_or(11.0)),
                bold_opt.unwrap_or_else(|| base.map(|b| b.bold_heading).unwrap_or(false)),
                italic_opt.unwrap_or_else(|| base.map(|b| b.italic).unwrap_or(false)),
                font_family_opt
                    .or_else(|| base.map(|b| b.font_family.as_str()))
                    .filter(|s| !s.is_empty()),
                base.and_then(|b| b.text_color),
                line_spacing_opt
                    .map(|v| (v as f32).clamp(0.8, 3.0))
                    .or_else(|| base.and_then(|b| b.line_spacing_multiple)),
            );
            if let Err(e) = ed.session_mut().doc.upsert_stylesheet_style(obj_style) {
                return Err(self.fail(WasmSessionError::Engine(e.to_string())));
            }
            splice_style_run(&mut snap.para_runs, p_start, p_end, Some(new_id), total);
            if let Err(e) = ed.session_mut().doc.write_body_snapshot(&snap) {
                return Err(self.fail(WasmSessionError::Engine(e.to_string())));
            }
            if let Some(owned) = self.editor.take() {
                let (session, layout_cfg) = owned.into_session_and_layout_config();
                self.editor = Some(Editor::from_session(
                    EditorSession::new(session.doc),
                    layout_cfg,
                ));
            }
        }

        self.invalidate_raster_cache();
        self.revision += 1;
        self.dirty = true;
        Ok(())
    }

    /// Updates document page setup (paper size, orientation, margins, headers/footers, facing pages, mode, background).
    pub fn set_page_setup_json(&mut self, raw_json: &str) -> Result<(), WasmSessionError> {
        self.clear_error();
        let val =
            parse_json(raw_json).map_err(|e| self.fail(WasmSessionError::InvalidEditPayload(e)))?;
        let obj = val.as_object().ok_or_else(|| {
            self.fail(WasmSessionError::InvalidEditPayload(
                "expected object".to_string(),
            ))
        })?;
        let Some(ed) = self.editor.as_mut() else {
            return Err(self.fail(WasmSessionError::NoDocumentOpen));
        };
        if let Err(e) = ed.session_mut().flush_to_document() {
            return Err(self.fail(WasmSessionError::Engine(e.to_string())));
        }

        let mut setup = ed.session_mut().doc.page_setup().unwrap_or_default();
        if let Some(pid) = obj.get("paperId").and_then(JsonValue::as_str) {
            setup.paper_id = pid.to_string();
            match pid {
                "iso-a4" => {
                    setup.page_width_pt = 595.28;
                    setup.page_height_pt = 841.89;
                }
                "na-letter" => {
                    setup.page_width_pt = 612.0;
                    setup.page_height_pt = 792.0;
                }
                "na-legal" => {
                    setup.page_width_pt = 612.0;
                    setup.page_height_pt = 1008.0;
                }
                "iso-a5" => {
                    setup.page_width_pt = 419.53;
                    setup.page_height_pt = 595.28;
                }
                _ => {}
            }
        }
        if let Some(w) = obj.get("pageWidthPt").and_then(JsonValue::as_f64) {
            setup.page_width_pt = (w as f32).clamp(144.0, 2400.0);
        }
        if let Some(h) = obj.get("pageHeightPt").and_then(JsonValue::as_f64) {
            setup.page_height_pt = (h as f32).clamp(144.0, 2400.0);
        }
        if let Some(landscape) = obj.get("landscape").and_then(JsonValue::as_bool) {
            let needs_swap = (landscape && setup.page_width_pt < setup.page_height_pt)
                || (!landscape && setup.page_width_pt > setup.page_height_pt);
            if needs_swap {
                std::mem::swap(&mut setup.page_width_pt, &mut setup.page_height_pt);
            }
        }
        if let Some(v) = obj.get("leftMarginPt").and_then(JsonValue::as_f64) {
            setup.left_margin_pt = (v as f32).clamp(0.0, 288.0);
        }
        if let Some(v) = obj.get("rightMarginPt").and_then(JsonValue::as_f64) {
            setup.right_margin_pt = (v as f32).clamp(0.0, 288.0);
        }
        if let Some(v) = obj.get("topMarginPt").and_then(JsonValue::as_f64) {
            setup.top_margin_pt = (v as f32).clamp(0.0, 288.0);
        }
        if let Some(v) = obj.get("bottomMarginPt").and_then(JsonValue::as_f64) {
            setup.bottom_margin_pt = (v as f32).clamp(0.0, 288.0);
        }
        if let Some(v) = obj.get("headerMarginPt").and_then(JsonValue::as_f64) {
            setup.header_margin_pt = (v as f32).clamp(0.0, 144.0);
        }
        if let Some(v) = obj.get("footerMarginPt").and_then(JsonValue::as_f64) {
            setup.footer_margin_pt = (v as f32).clamp(0.0, 144.0);
        }

        if let Some(doc_comp) = ed
            .session_mut()
            .doc
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
        {
            if let Ok(objs) = doc_comp.ensure_decoded() {
                if let Some(root) = objs
                    .iter_mut()
                    .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
                {
                    if let Some(msg) = root.primary_message_mut() {
                        msg.set_f32(30, setup.page_width_pt);
                        msg.set_f32(31, setup.page_height_pt);
                        msg.set_f32(32, setup.left_margin_pt);
                        msg.set_f32(33, setup.right_margin_pt);
                        msg.set_f32(34, setup.top_margin_pt);
                        msg.set_f32(35, setup.bottom_margin_pt);
                        msg.set_f32(36, setup.header_margin_pt);
                        msg.set_f32(37, setup.footer_margin_pt);
                        msg.set_str(44, &setup.paper_id);
                    }
                }
                if let pgx2_container::ComponentSlot::Decoded { dirty, .. } = doc_comp {
                    *dirty = true;
                }
            }
        }
        ed.session_mut().doc.meta_generation = ed.session().doc.meta_generation.wrapping_add(1);

        let header_override = obj.get("headerText").and_then(JsonValue::as_str);
        let footer_override = obj.get("footerText").and_then(JsonValue::as_str);
        if header_override.is_some() || footer_override.is_some() {
            let h = header_override.unwrap_or(&setup.header_text);
            let f = footer_override.unwrap_or(&setup.footer_text);
            if let Err(e) = ed.session_mut().doc.set_header_footer(h, f) {
                return Err(self.fail(WasmSessionError::Engine(e.to_string())));
            }
        }
        if let (Some(hs), Some(fs)) = (
            obj.get("headerSlots").and_then(JsonValue::as_array),
            obj.get("footerSlots").and_then(JsonValue::as_array),
        ) {
            let h0 = hs.first().and_then(JsonValue::as_str).unwrap_or("");
            let h1 = hs.get(1).and_then(JsonValue::as_str).unwrap_or("");
            let h2 = hs.get(2).and_then(JsonValue::as_str).unwrap_or("");
            let f0 = fs.first().and_then(JsonValue::as_str).unwrap_or("");
            let f1 = fs.get(1).and_then(JsonValue::as_str).unwrap_or("");
            let f2 = fs.get(2).and_then(JsonValue::as_str).unwrap_or("");
            if let Err(e) = ed.set_three_slot_header_footer(0, (h0, h1, h2), (f0, f1, f2)) {
                return Err(self.fail(WasmSessionError::Engine(e.to_string())));
            }
        }
        if let Some(fp) = obj.get("facingPages").and_then(JsonValue::as_bool) {
            let mut spec = ed.facing_pages().unwrap_or_default();
            spec.enabled = fp;
            if let Err(e) = ed.set_facing_pages(spec) {
                return Err(self.fail(WasmSessionError::Engine(e.to_string())));
            }
        }
        if let Some(mode_s) = obj.get("documentMode").and_then(JsonValue::as_str) {
            let mode = if mode_s == "page_layout_canvas" {
                DocumentMode::PageLayout
            } else {
                DocumentMode::WordProcessing
            };
            if let Err(e) = ed.set_document_mode(mode) {
                return Err(self.fail(WasmSessionError::Engine(e.to_string())));
            }
        }
        if let Some(bg) = obj.get("sectionBackgroundHex") {
            let color = bg.as_str().and_then(parse_hex_color);
            let _ = ed.set_section_background_color(0, color);
        }

        ed.optimizer_mut().memo_cache.doc_meta = None;
        self.invalidate_raster_cache();
        self.revision += 1;
        self.dirty = true;
        Ok(())
    }

    /// Mutates a single table cell from JSON `{ tableIndex, row, col, text|number|bool, align?, bold?, shaded? }`.
    pub fn mutate_table_cell_json(&mut self, raw_json: &str) -> Result<(), WasmSessionError> {
        self.clear_error();
        let val =
            parse_json(raw_json).map_err(|e| self.fail(WasmSessionError::InvalidEditPayload(e)))?;
        let obj = val.as_object().ok_or_else(|| {
            self.fail(WasmSessionError::InvalidEditPayload(
                "expected object".to_string(),
            ))
        })?;
        let table_idx = obj
            .get("tableIndex")
            .and_then(JsonValue::as_usize)
            .unwrap_or(0);
        let row = obj.get("row").and_then(JsonValue::as_u32).unwrap_or(0);
        let col = obj.get("col").and_then(JsonValue::as_u32).unwrap_or(0);
        let value = if let Some(n) = obj.get("number").and_then(JsonValue::as_f64) {
            CellValue::Number(n)
        } else if let Some(b) = obj.get("bool").and_then(JsonValue::as_bool) {
            CellValue::Bool(b)
        } else if let Some(t) = obj.get("text").and_then(JsonValue::as_str) {
            if t.is_empty() {
                CellValue::Empty
            } else {
                CellValue::Text(t.to_string())
            }
        } else {
            CellValue::Empty
        };
        let align = match obj.get("align").and_then(JsonValue::as_str) {
            Some("center") => CellAlign::Center,
            Some("right") => CellAlign::Right,
            _ => CellAlign::Auto,
        };
        let cell = TableCell::from_value(
            value,
            align,
            1,
            1,
            obj.get("bold")
                .and_then(JsonValue::as_bool)
                .unwrap_or(false),
            obj.get("shaded")
                .and_then(JsonValue::as_bool)
                .unwrap_or(false),
        );
        let Some(ed) = self.editor.as_mut() else {
            return Err(self.fail(WasmSessionError::NoDocumentOpen));
        };
        if let Err(e) = ed
            .session_mut()
            .mutate_table_cell(table_idx, row, col, cell)
        {
            return Err(self.fail(WasmSessionError::Engine(e.to_string())));
        }
        self.invalidate_raster_cache();
        self.revision += 1;
        self.dirty = true;
        Ok(())
    }

    /// Inserts a footnote at UTF-16 offset `offset`.
    pub fn insert_footnote(&mut self, offset: u32, text: &str) -> Result<u32, WasmSessionError> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            return Err(self.fail(WasmSessionError::NoDocumentOpen));
        };
        let total = ed.session().snapshot().text.encode_utf16().count() as u32;
        let clamped = offset.min(total);
        let oid = match ed
            .session_mut()
            .insert_footnote_at(Utf16Offset(clamped), text)
        {
            Ok(id) => id,
            Err(e) => return Err(self.fail(WasmSessionError::Engine(e.to_string()))),
        };
        self.caret_utf16 = clamped.saturating_add(1);
        self.invalidate_raster_cache();
        self.revision += 1;
        self.dirty = true;
        Ok(oid.0 as u32)
    }

    /// Deletes a footnote anchor at UTF-16 offset `offset`.
    pub fn delete_footnote(&mut self, offset: u32) -> Result<(), WasmSessionError> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            return Err(self.fail(WasmSessionError::NoDocumentOpen));
        };
        if let Err(e) = ed.session_mut().delete_footnote_at(Utf16Offset(offset)) {
            return Err(self.fail(WasmSessionError::Engine(e.to_string())));
        }
        self.invalidate_raster_cache();
        self.revision += 1;
        self.dirty = true;
        Ok(())
    }

    /// Inserts a hyperlink over `[start_u16, end_u16)` pointing to `url`.
    pub fn insert_hyperlink(
        &mut self,
        start_u16: u32,
        end_u16: u32,
        url: &str,
    ) -> Result<u32, WasmSessionError> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            return Err(self.fail(WasmSessionError::NoDocumentOpen));
        };
        let oid = match ed.session_mut().insert_hyperlink(
            Utf16Offset(start_u16),
            Utf16Offset(end_u16),
            url,
        ) {
            Ok(id) => id,
            Err(e) => return Err(self.fail(WasmSessionError::Engine(e.to_string()))),
        };
        self.invalidate_raster_cache();
        self.revision += 1;
        self.dirty = true;
        Ok(oid.0 as u32)
    }

    /// Inserts a Table of Contents block with `title` and `scope` (`0`=document, `1`=section, `2`=to next TOC).
    pub fn insert_toc(&mut self, title: &str, scope_code: u32) -> Result<u32, WasmSessionError> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            return Err(self.fail(WasmSessionError::NoDocumentOpen));
        };
        let scope = TocScope::from_u64(u64::from(scope_code));
        let oid = match ed.insert_table_of_contents(title, scope, None) {
            Ok(id) => id,
            Err(e) => return Err(self.fail(WasmSessionError::Engine(e.to_string()))),
        };
        self.invalidate_raster_cache();
        self.revision += 1;
        self.dirty = true;
        Ok(oid.0 as u32)
    }

    /// Accepts (`accept == true`) or rejects (`accept == false`) all tracked changes in the document.
    pub fn resolve_tracked_changes(&mut self, accept: bool) -> Result<usize, WasmSessionError> {
        self.clear_error();
        let Some(ed) = self.editor.as_mut() else {
            return Err(self.fail(WasmSessionError::NoDocumentOpen));
        };
        let count = if accept {
            ed.accept_all_tracked_changes()
        } else {
            ed.reject_all_tracked_changes()
        }
        .map_err(|e| self.fail(WasmSessionError::Engine(e.to_string())))?;
        if count > 0 {
            self.invalidate_raster_cache();
            self.revision += 1;
            self.dirty = true;
        }
        Ok(count)
    }
}

fn resolve_nearest_line_utf16(page: &pgx2::PageScene, x_pt: f32, y_pt: f32) -> u32 {
    let mut best_line = None;
    let mut best_dist = f32::MAX;
    for line in &page.lines {
        let y0 = line.y.to_f32();
        let y1 = y0 + line.height.to_f32().max(line.font_size.to_f32()).max(10.0);
        let dy = if y_pt < y0 {
            y0 - y_pt
        } else if y_pt > y1 {
            y_pt - y1
        } else {
            0.0
        };
        let lx0 = line.x.to_f32();
        let lx1 = lx0 + line.width.to_f32().max(1.0);
        let dx = if x_pt < lx0 {
            lx0 - x_pt
        } else if x_pt > lx1 {
            x_pt - lx1
        } else {
            0.0
        };
        let score = dy * 8.0 + dx;
        if score < best_dist {
            best_dist = score;
            best_line = Some(line);
        }
    }
    let Some(line) = best_line else {
        return 0;
    };
    let lx0 = line.x.to_f32();
    let rel_x = x_pt - lx0;
    if rel_x <= 0.0 {
        return line.utf16_start;
    }
    let lw = line.width.to_f32().max(0.0);
    if rel_x >= lw {
        return line.utf16_end;
    }
    if let Some(shaped) = line.shaped.as_ref() {
        let local_u16 = shaped.hit_test_utf16_at_x(pgx2_contracts::Q26Pt::from_pt_f32(rel_x));
        if local_u16 >= line.utf16_start && local_u16 <= line.utf16_end {
            return local_u16;
        }
        return line
            .utf16_start
            .saturating_add(local_u16)
            .min(line.utf16_end);
    }
    let span = line.utf16_end.saturating_sub(line.utf16_start);
    let frac = (rel_x / lw.max(1.0)).clamp(0.0, 1.0);
    line.utf16_start
        .saturating_add(((span as f32) * frac).round() as u32)
        .min(line.utf16_end)
}

fn locate_match_rect(
    scene: &pgx2_layout::SceneGraph,
    s_u16: u32,
    e_u16: u32,
) -> (usize, f32, f32, f32, f32) {
    for (p_idx, page) in scene.pages.iter().enumerate() {
        for line in &page.lines {
            if s_u16 >= line.utf16_start && s_u16 <= line.utf16_end {
                let dx0 = compute_line_caret_dx_pt(line, s_u16);
                let dx1 = compute_line_caret_dx_pt(line, e_u16.min(line.utf16_end));
                let x = line.x.to_f32() + dx0;
                let y = line.y.to_f32();
                let w = (dx1 - dx0).max(6.0);
                let h = line.height.to_f32().max(line.font_size.to_f32()).max(12.0);
                return (p_idx, x, y, w, h);
            }
        }
    }
    (0, 0.0, 0.0, 0.0, 0.0)
}
