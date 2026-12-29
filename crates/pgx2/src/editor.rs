#![forbid(unsafe_code)]

//! Interactive `Editor` and `BatchTx` document editing, layout, and export API.

use crate::*;

/// Staged batch of UTF-16 text replacements fused by `Editor::batch`.
pub struct BatchTx {
    staged: Vec<FusedReplaceInterval>,
}

impl BatchTx {
    /// Queues a replacement over the UTF-16 range `[start_u16, end_u16)`.
    pub fn replace(&mut self, start_u16: u32, end_u16: u32, text: &str) -> &mut Self {
        self.staged
            .push(FusedReplaceInterval::new(start_u16, end_u16, text));
        self
    }

    /// Queues an insertion at UTF-16 offset `pos_u16`.
    pub fn insert(&mut self, pos_u16: u32, text: &str) -> &mut Self {
        self.replace(pos_u16, pos_u16, text)
    }
}

/// High-level interactive `.pages` document editor with layout, rasterization, and export APIs.
#[non_exhaustive]
pub struct Editor {
    pub(crate) session: EditorSession,
    #[cfg(feature = "query")]
    pub(crate) optimizer: QueryOptimizer,
    #[cfg(feature = "query")]
    pub(crate) exec_memo: ExecutionMemoCache,
    #[cfg(feature = "layout")]
    pub(crate) layout_cfg: LayoutConfig,
}

impl Editor {
    /// Returns an immutable reference to the underlying `EditorSession`.
    pub fn session(&self) -> &EditorSession {
        &self.session
    }

    /// Returns a mutable reference to the underlying `EditorSession`.
    pub fn session_mut(&mut self) -> &mut EditorSession {
        &mut self.session
    }

    /// Returns an immutable reference to the active `LayoutConfig`.
    #[cfg(feature = "layout")]
    pub fn layout_config(&self) -> &LayoutConfig {
        &self.layout_cfg
    }

    /// Returns a mutable reference to the active `LayoutConfig`.
    #[cfg(feature = "layout")]
    pub fn layout_config_mut(&mut self) -> &mut LayoutConfig {
        &mut self.layout_cfg
    }

    /// Returns an immutable reference to the cost-based `QueryOptimizer`.
    #[cfg(feature = "query")]
    pub fn optimizer(&self) -> &QueryOptimizer {
        &self.optimizer
    }

    /// Returns a mutable reference to the cost-based `QueryOptimizer`.
    #[cfg(feature = "query")]
    pub fn optimizer_mut(&mut self) -> &mut QueryOptimizer {
        &mut self.optimizer
    }

    /// Clears cached incremental page rasterization framebuffers on this editor.
    #[cfg(feature = "query")]
    pub fn clear_render_cache(&mut self) {
        self.exec_memo.page_raster_memo.clear();
    }

    /// Runs memoized chart layout through this editor's internal optimizer and memo cache.
    #[cfg(all(feature = "query", feature = "chart"))]
    #[doc(hidden)]
    pub fn memoized_chart_layout(
        &mut self,
        spec: &ChartSpec,
        budget: &SecurityBudget,
    ) -> Result<(pgx2_chart::ChartLayoutPlan, PhysicalPlan), Pgx2Diagnostic> {
        Ok(execute_memoized_chart_layout(
            &mut self.optimizer,
            &mut self.exec_memo,
            &self.session.doc,
            &self.session.dirty_paragraphs,
            spec,
            budget,
        )?)
    }

    /// Runs memoized equation typesetting through this editor's internal optimizer and memo cache.
    #[cfg(all(feature = "query", feature = "equation"))]
    #[doc(hidden)]
    #[allow(clippy::too_many_arguments)]
    pub fn memoized_equation_typeset(
        &mut self,
        latex: &str,
        font_size_pt: f32,
        display_mode: bool,
        color_rgba: u32,
        budget: &SecurityBudget,
    ) -> Result<(CompiledEquationBundle, PhysicalPlan), Pgx2Diagnostic> {
        Ok(execute_memoized_equation_typeset(
            &mut self.optimizer,
            &mut self.exec_memo,
            &self.session.doc,
            &self.session.dirty_paragraphs,
            latex,
            font_size_pt,
            display_mode,
            color_rgba,
            budget,
        )?)
    }

    /// Runs incremental workbook formula recalculation through this editor's optimizer.
    #[cfg(all(feature = "query", feature = "calc"))]
    #[doc(hidden)]
    pub fn incremental_workbook_recalc(
        &mut self,
        wb: &mut pgx2_calc::CalcWorkbook,
    ) -> Result<(RecalcStats, PhysicalPlan), Pgx2Diagnostic> {
        Ok(execute_incremental_workbook_recalc(
            &mut self.optimizer,
            &self.session.doc,
            &self.session.dirty_paragraphs,
            wb,
        )?)
    }

    /// Projects a single numeric column from a packed BNC v5 archive through this editor's optimizer.
    #[cfg(feature = "query")]
    #[doc(hidden)]
    pub fn bnc_column_projection_f64(
        &mut self,
        archive: &pgx2_table::PackedTableBncArchive,
        col: u32,
    ) -> (Vec<(u32, f64)>, PhysicalPlan) {
        execute_bnc_column_projection_f64(
            &mut self.optimizer,
            &self.session.doc,
            &self.session.dirty_paragraphs,
            archive,
            col,
        )
    }

    /// Optimizes a logical query plan against this editor's active document and dirty bitset.
    #[cfg(feature = "query")]
    #[doc(hidden)]
    pub fn optimize_logical_plan(&mut self, logical: &pgx2_query::LogicalPlan) -> PhysicalPlan {
        self.optimizer
            .optimize(&self.session.doc, &self.session.dirty_paragraphs, logical)
    }

    /// Reuses unchanged page SVGs for an already-paginated `SceneGraph`.
    #[cfg(all(feature = "layout", feature = "query"))]
    #[doc(hidden)]
    pub fn reuse_scene_page_svgs(
        &mut self,
        prev_svgs: &[String],
        prev_digests: &[u64],
        scene: &SceneGraph,
        dpi: Dpi,
    ) -> (Vec<String>, pgx2_query::PageDirtyMask256, PhysicalPlan) {
        self.optimizer.execute_incremental_page_svgs(
            &self.session.doc,
            &self.session.dirty_paragraphs,
            prev_svgs,
            prev_digests,
            scene,
            dpi,
        )
    }

    /// Consumes this `Editor` and returns its underlying `EditorSession` and `LayoutConfig`.
    #[cfg(feature = "layout")]
    #[doc(hidden)]
    pub fn into_session_and_layout_config(self) -> (EditorSession, LayoutConfig) {
        (self.session, self.layout_cfg)
    }
    /// Wraps an existing `EditorSession` and `LayoutConfig` into an `Editor`.
    #[cfg(feature = "layout")]
    pub fn from_session(session: EditorSession, layout_cfg: LayoutConfig) -> Self {
        Self {
            session,
            #[cfg(feature = "query")]
            optimizer: QueryOptimizer::new(),
            #[cfg(feature = "query")]
            exec_memo: ExecutionMemoCache::new(),
            layout_cfg,
        }
    }

    /// Wraps an existing `EditorSession` without requiring the `layout` feature.
    #[doc(hidden)]
    pub fn from_session_headless(session: EditorSession) -> Self {
        Self {
            session,
            #[cfg(feature = "query")]
            optimizer: QueryOptimizer::new(),
            #[cfg(feature = "query")]
            exec_memo: ExecutionMemoCache::new(),
            #[cfg(feature = "layout")]
            layout_cfg: LayoutConfig::default(),
        }
    }

    pub(crate) fn from_session_default_config(session: EditorSession) -> Self {
        Self {
            session,
            #[cfg(feature = "query")]
            optimizer: QueryOptimizer::new(),
            #[cfg(feature = "query")]
            exec_memo: ExecutionMemoCache::new(),
            #[cfg(feature = "layout")]
            layout_cfg: LayoutConfig::with_system_fonts(),
        }
    }

    /// Parses SFNT/TTC font metadata from `path` at `face_index` under `SecurityBudget::strict_default`.
    #[cfg(feature = "layout")]
    #[doc(hidden)]
    pub fn inspect_font_path(path: &Path, face_index: usize) -> Result<FontFace, Pgx2Diagnostic> {
        let budget = SecurityBudget::strict_default();
        Ok(FontFace::load_path(path, face_index, &budget)?)
    }

    /// Classifies an in-memory `.pages` container and extracts `.iwpv2` encryption metadata if present.
    #[cfg(feature = "crypto")]
    pub fn inspect_bytes(
        bytes: &[u8],
    ) -> Result<(ContainerFormatKind, Option<EncryptedArchiveSummary>), Pgx2Diagnostic> {
        let budget = SecurityBudget::strict_default();
        let kind = classify_container_bytes(bytes)?;
        let enc = if kind.is_encrypted() {
            let entries = pgx2_container::read_zip_entries_with_budget(bytes, &budget)?;
            inspect_encrypted_zip_entries(&entries)?
        } else {
            None
        };
        Ok((kind, enc))
    }

    /// Classifies a `.pages` file or directory bundle on disk and inspects encryption metadata.
    #[cfg(feature = "crypto")]
    pub fn inspect_path(
        path: &Path,
    ) -> Result<(ContainerFormatKind, Option<EncryptedArchiveSummary>), Pgx2Diagnostic> {
        if path.is_dir() {
            let kind = classify_container_path(path)?;
            return Ok((kind, None));
        }
        let bytes = std::fs::read(path).map_err(|e| ContainerError::IoError(e.to_string()))?;
        Self::inspect_bytes(&bytes)
    }

    /// Opens an IWA or legacy '09 `.pages` archive from memory using default system fonts.
    pub fn open_bytes(bytes: &[u8]) -> Result<Self, Pgx2Diagnostic> {
        let doc = match PagesDocument::open_zip_bytes(bytes) {
            Ok(d) => d,
            #[cfg(feature = "legacy09")]
            Err(ModelError::Container(ContainerError::LegacyIwork09Unsupported)) => {
                let budget = SecurityBudget::strict_default();
                let doc09 = open_pages09_zip_bytes(bytes, &budget)?;
                migrate_pages09_to_iwa(&doc09)?
            }
            Err(e) => return Err(Pgx2Diagnostic::from(e)),
        };
        Ok(Self::from_session_default_config(EditorSession::new(doc)))
    }

    /// Opens an IWA file, directory bundle, or legacy '09 `.pages` archive from disk.
    pub fn open_path(path: &Path) -> Result<Self, Pgx2Diagnostic> {
        let doc = match PagesDocument::open_path(path) {
            Ok(d) => d,
            #[cfg(feature = "legacy09")]
            Err(ModelError::Container(ContainerError::LegacyIwork09Unsupported)) => {
                let budget = SecurityBudget::strict_default();
                let doc09 = if path.is_dir() {
                    open_pages09_dir(path, &budget)?
                } else {
                    let bytes =
                        std::fs::read(path).map_err(|e| ContainerError::IoError(e.to_string()))?;
                    open_pages09_zip_bytes(&bytes, &budget)?
                };
                migrate_pages09_to_iwa(&doc09)?
            }
            Err(e) => return Err(Pgx2Diagnostic::from(e)),
        };
        Ok(Self::from_session_default_config(EditorSession::new(doc)))
    }

    /// Decrypts and opens a password-protected `.iwpv2` `.pages` archive from memory.
    #[cfg(feature = "crypto")]
    pub fn open_bytes_with_password(bytes: &[u8], password: &str) -> Result<Self, Pgx2Diagnostic> {
        let budget = SecurityBudget::strict_default();
        let entries = pgx2_container::read_zip_entries_with_budget(bytes, &budget)?;
        let (decrypted_entries, _) = decrypt_zip_entries_all(&entries, password, &budget)?;
        let pkg = PagesPackage::from_outer_entries_with_budget(decrypted_entries, &budget)?;
        let doc = PagesDocument::from_package(pkg)?;
        Ok(Self::from_session_default_config(EditorSession::new(doc)))
    }

    /// Audits every `.iwa` component in the active document and reports known vs. unknown IWA message types.
    #[doc(hidden)]
    pub fn audit_iwa_object_coverage(
        &mut self,
    ) -> Result<pgx2_model::IwaObjectCoverageReport, Pgx2Diagnostic> {
        self.session.flush_to_document()?;
        Ok(self.session.doc.audit_iwa_object_coverage()?)
    }

    /// Decrypts and opens a password-protected `.iwpv2` `.pages` file from disk.
    #[cfg(feature = "crypto")]
    pub fn open_path_with_password(path: &Path, password: &str) -> Result<Self, Pgx2Diagnostic> {
        let bytes = std::fs::read(path).map_err(|e| ContainerError::IoError(e.to_string()))?;
        Self::open_bytes_with_password(&bytes, password)
    }

    /// Selectively decrypts only requested IWA components from an encrypted archive.
    #[cfg(all(feature = "crypto", feature = "query"))]
    #[doc(hidden)]
    pub fn open_encrypted_projected(
        bytes: &[u8],
        password: &str,
        include_tables: bool,
        include_media: bool,
    ) -> Result<(Self, PhysicalPlan, DecryptionStats), Pgx2Diagnostic> {
        let budget = SecurityBudget::strict_default();
        Self::open_encrypted_projected_with_budget(
            bytes,
            password,
            &budget,
            include_tables,
            include_media,
        )
    }

    /// Selectively decrypts only requested IWA components under a caller-specified `SecurityBudget`.
    #[cfg(all(feature = "crypto", feature = "query"))]
    #[doc(hidden)]
    pub fn open_encrypted_projected_with_budget(
        bytes: &[u8],
        password: &str,
        budget: &SecurityBudget,
        include_tables: bool,
        include_media: bool,
    ) -> Result<(Self, PhysicalPlan, DecryptionStats), Pgx2Diagnostic> {
        budget.validate()?;
        let mut opt = QueryOptimizer::new();
        let (doc, plan, stats) = open_encrypted_selective(
            &mut opt,
            bytes,
            password,
            budget,
            include_tables,
            include_media,
        )?;
        let ed = Self {
            session: EditorSession::new(doc),
            optimizer: opt,
            exec_memo: ExecutionMemoCache::new(),
            layout_cfg: LayoutConfig::default(),
        };
        Ok((ed, plan, stats))
    }

    #[cfg(feature = "layout")]
    #[doc(hidden)]
    pub fn with_korean_system_fonts(mut self, regular_ttc: &Path, bold_ttc: &Path) -> Self {
        if let Ok(r) = OpenTypeMetrics::load_path(regular_ttc, "KR") {
            self.layout_cfg.regular_font = Some(r);
        }
        if let Ok(b) = OpenTypeMetrics::load_path(bold_ttc, "KR") {
            self.layout_cfg.bold_font = Some(b);
        }
        let budget = SecurityBudget::strict_default();
        if let Ok(sf) = FontFace::load_preferred_face(regular_ttc, "Regular", &budget) {
            self.layout_cfg.shaping_face = Some(sf);
        }
        if let Ok(bf) = FontFace::load_preferred_face(bold_ttc, "Bold", &budget) {
            self.layout_cfg.bold_shaping_face = Some(bf);
        }
        self
    }

    #[cfg(feature = "layout")]
    #[doc(hidden)]
    pub fn with_shaping_font(mut self, face: FontFace) -> Self {
        self.layout_cfg.shaping_face = Some(face);
        self
    }

    #[cfg(feature = "layout")]
    #[doc(hidden)]
    pub fn with_shaping_font_pair(mut self, regular: FontFace, bold: FontFace) -> Self {
        self.layout_cfg.shaping_face = Some(regular);
        self.layout_cfg.bold_shaping_face = Some(bold);
        self
    }

    #[cfg(feature = "layout")]
    #[doc(hidden)]
    pub fn with_system_font_registry(mut self) -> Self {
        let reg = FontRegistry::shared_system_defaults();
        if let Some((rid, f0)) = reg.resolve_font_style("HelveticaNeue", false, false, false) {
            self.layout_cfg.primary_registry_face_id = rid;
            if self.layout_cfg.shaping_face.is_none() {
                self.layout_cfg.shaping_face = Some(f0.clone());
            }
        } else if let Some(f0) = reg.face(0).cloned() {
            if self.layout_cfg.shaping_face.is_none() {
                self.layout_cfg.shaping_face = Some(f0);
            }
        }
        if let Some((_, fb)) = reg.resolve_font_style("HelveticaNeue", true, false, false) {
            if self.layout_cfg.bold_shaping_face.is_none() {
                self.layout_cfg.bold_shaping_face = Some(fb.clone());
            }
        }
        self.layout_cfg.font_registry = Some((*reg).clone());
        self
    }

    #[cfg(feature = "layout")]
    #[doc(hidden)]
    pub fn with_font_dir(mut self, dir: &Path) -> Self {
        let budget = SecurityBudget::strict_default();
        let mut reg = self
            .layout_cfg
            .font_registry
            .take()
            .unwrap_or_else(|| (*FontRegistry::shared_system_defaults()).clone());
        let _ = reg.load_font_dir(dir, &budget);
        if let Some(f0) = reg.face(0).cloned() {
            if self.layout_cfg.shaping_face.is_none() {
                self.layout_cfg.shaping_face = Some(f0);
            }
        }
        self.layout_cfg.font_registry = Some(reg);
        self
    }

    #[cfg(feature = "layout")]
    pub fn with_font_bytes(mut self, bytes: Vec<u8>) -> Result<Self, Pgx2Diagnostic> {
        let budget = SecurityBudget::strict_default();
        let mut reg = self
            .layout_cfg
            .font_registry
            .take()
            .unwrap_or_else(|| (*FontRegistry::shared_system_defaults()).clone());
        let ids = reg.register_font_collection_bytes(bytes, &budget)?;
        if let Some(&first_id) = ids.first() {
            if let Some(f) = reg.face(first_id).cloned() {
                self.layout_cfg.primary_registry_face_id = first_id;
                self.layout_cfg.shaping_face = Some(f);
            }
        }
        self.layout_cfg.font_registry = Some(reg);
        Ok(self)
    }

    #[cfg(feature = "layout")]
    #[doc(hidden)]
    pub fn without_system_fonts(mut self) -> Self {
        self.layout_cfg.shaping_face = None;
        self.layout_cfg.bold_shaping_face = None;
        self.layout_cfg.font_registry = None;
        self
    }

    #[cfg(feature = "layout")]
    #[doc(hidden)]
    pub fn with_vector_glyph_outlines(mut self, enabled: bool) -> Self {
        self.layout_cfg.glyph_render_mode = if enabled {
            GlyphRenderMode::VectorOutlinePaths
        } else {
            GlyphRenderMode::NativeSvgText
        };
        self
    }

    #[cfg(feature = "layout")]
    pub fn with_writing_mode(mut self, mode: WritingMode) -> Self {
        self.layout_cfg.writing_mode = mode;
        if mode.is_vertical() {
            self.layout_cfg.opentype_features = OpenTypeFeatureSet::standard_vertical();
        }
        self
    }

    #[cfg(feature = "layout")]
    #[doc(hidden)]
    pub fn with_knuth_plass(mut self, enabled: bool) -> Self {
        self.layout_cfg.use_knuth_plass = enabled;
        self
    }

    #[cfg(feature = "query")]
    #[doc(hidden)]
    pub fn shape_text(&mut self, text: &str, font_size_pt: f32) -> Option<ShapedLine> {
        let q_size = Q26Pt::from_pt_f32(font_size_pt);
        if let Some(reg) = &self.layout_cfg.font_registry {
            return TextShaper::shape_line_with_registry(
                text,
                0,
                reg,
                self.layout_cfg.primary_registry_face_id,
                q_size,
                &self.layout_cfg.opentype_features,
                ParagraphDirection::Auto,
                &mut self.optimizer.memo_cache.word_cache,
            );
        }
        let face = self.layout_cfg.active_shaping_face(false)?;
        Some(TextShaper::shape_line_single_face(
            text,
            0,
            face,
            q_size,
            &self.layout_cfg.opentype_features,
            ParagraphDirection::Auto,
            &mut self.optimizer.memo_cache.word_cache,
        ))
    }

    #[cfg(feature = "query")]
    #[doc(hidden)]
    pub fn explain_typography_shaping(&mut self) -> PhysicalPlan {
        let snap = self.session.snapshot();
        let para_count = snap.text.split('\n').count().max(1);
        let u16_len = snap.text.encode_utf16().count();
        let mask = self
            .layout_cfg
            .active_shaping_face(false)
            .map(|f| f.table_mask())
            .unwrap_or_default();
        let has_cascade = self
            .layout_cfg
            .font_registry
            .as_ref()
            .is_some_and(|r| r.face_count() > 1);
        let vec_mode = self.layout_cfg.glyph_render_mode == GlyphRenderMode::VectorOutlinePaths;
        self.optimizer.optimize(
            &self.session.doc,
            &self.session.dirty_paragraphs,
            &LogicalPlan::TypographyShapingQuery {
                paragraph_count: para_count,
                utf16_code_units: u16_len,
                font_table_mask: mask,
                has_fallback_cascade: has_cascade,
                vector_outline_mode: vec_mode,
            },
        )
    }

    #[cfg(feature = "query")]
    pub fn batch<F>(&mut self, label: &str, f: F) -> Result<PhysicalPlan, Pgx2Diagnostic>
    where
        F: FnOnce(&mut BatchTx),
    {
        let mut tx = BatchTx { staged: Vec::new() };
        f(&mut tx);
        let plan = self.optimizer.optimize(
            &self.session.doc,
            &self.session.dirty_paragraphs,
            &LogicalPlan::FuseEditBatch {
                raw_edits: tx.staged,
            },
        );
        self.session
            .apply_fused_intervals(&plan.fused_intervals, label)?;
        Ok(plan)
    }

    /// Lays out the active document into a [`SceneGraph`] without requiring the `query` optimizer.
    #[cfg(feature = "layout")]
    pub fn paginate(&mut self, dpi: Dpi) -> Result<SceneGraph, Pgx2Diagnostic> {
        #[cfg(feature = "query")]
        {
            Ok(self.layout(dpi)?.0)
        }
        #[cfg(not(feature = "query"))]
        {
            let _ = dpi;
            self.session.flush_to_document()?;
            Ok(pgx2_layout::paginate_document(
                &mut self.session.doc,
                &self.layout_cfg,
            )?)
        }
    }

    #[cfg(feature = "query")]
    pub fn layout(&mut self, dpi: Dpi) -> Result<(SceneGraph, PhysicalPlan), Pgx2Diagnostic> {
        let res =
            self.optimizer
                .execute_incremental_layout(&mut self.session, &self.layout_cfg, dpi)?;
        Ok(res)
    }

    #[cfg(feature = "query")]
    #[doc(hidden)]
    pub fn explain_analyze_layout(
        &mut self,
        dpi: Dpi,
    ) -> Result<(SceneGraph, ExplainAnalyzeReport), Pgx2Diagnostic> {
        let res = self.optimizer.explain_analyze_incremental_layout(
            &mut self.session,
            &self.layout_cfg,
            dpi,
        )?;
        Ok(res)
    }

    #[cfg(feature = "query")]
    #[doc(hidden)]
    pub fn explain_viewport(&mut self, dpi: Dpi, y_min_px: i32, y_max_px: i32) -> String {
        let plan = self.optimizer.optimize(
            &self.session.doc,
            &self.session.dirty_paragraphs,
            &LogicalPlan::ViewportRender {
                dpi,
                y_min_px,
                y_max_px,
                projected_fields: ColumnMask::from_fields(&[3, 5, 8, 9, 12, 16, 17]),
            },
        );
        plan.explain(&self.optimizer.stats)
    }

    #[cfg(feature = "query")]
    #[doc(hidden)]
    pub fn explain_spatial_region(
        &mut self,
        dpi: Dpi,
        page_index: usize,
        x_min_px: i32,
        y_min_px: i32,
        x_max_px: i32,
        y_max_px: i32,
    ) -> PhysicalPlan {
        self.optimizer.optimize(
            &self.session.doc,
            &self.session.dirty_paragraphs,
            &LogicalPlan::SpatialRegionQuery {
                dpi,
                page_index,
                x_min_px,
                y_min_px,
                x_max_px,
                y_max_px,
                projected_fields: ColumnMask::from_fields(&[3, 5, 8, 9, 12, 16, 17]),
            },
        )
    }

    pub fn to_markdown(&mut self) -> Result<String, Pgx2Diagnostic> {
        self.session.flush_to_document()?;
        Ok(self.session.doc.to_markdown()?)
    }

    pub fn undo(&mut self) -> Result<Option<String>, Pgx2Diagnostic> {
        Ok(self.session.undo()?)
    }

    pub fn redo(&mut self) -> Result<Option<String>, Pgx2Diagnostic> {
        Ok(self.session.redo()?)
    }

    pub fn save_pages_bytes(&self) -> Result<Vec<u8>, Pgx2Diagnostic> {
        Ok(self.session.serialize_pages_bytes()?)
    }

    pub fn flush_and_save_pages_bytes(&mut self) -> Result<Vec<u8>, Pgx2Diagnostic> {
        self.session.flush_to_document()?;
        Ok(self.session.doc.package.to_zip_bytes()?)
    }

    /// Flushes edits, refreshes `Metadata/Properties.plist`, and saves a Deflate-compressed `.pages` ZIP archive.
    #[doc(hidden)]
    pub fn save_pages_bytes_compressed(&mut self) -> Result<Vec<u8>, Pgx2Diagnostic> {
        self.session.flush_to_document()?;
        let page_count: u32 = {
            #[cfg(feature = "layout")]
            {
                self.paginate(Dpi::Points72)
                    .map(|s| s.pages.len().max(1) as u32)
                    .unwrap_or(1)
            }
            #[cfg(not(feature = "layout"))]
            {
                1
            }
        };
        let mut updates = pgx2_container::PropertiesPlistUpdates::with_page_count(page_count);
        updates.revision = Some(env!("CARGO_PKG_VERSION").to_string());
        updates.build_version_history = Some(vec![format!("pgx2-{}", env!("CARGO_PKG_VERSION"))]);
        let budget = SecurityBudget::strict_default();
        self.session
            .doc
            .package
            .sync_properties_plist(&updates, &budget)?;
        Ok(self.session.doc.package.to_compressed_zip_bytes()?)
    }

    /// Begins a compound undo transaction group.
    #[doc(hidden)]
    pub fn begin_undo_group(&mut self, label: &str) {
        self.session.begin_undo_group(label);
    }

    /// Ends the current compound undo transaction group.
    #[doc(hidden)]
    pub fn end_undo_group(&mut self) -> bool {
        self.session.end_undo_group()
    }

    /// Returns whether a compound undo group is active.
    #[doc(hidden)]
    pub fn is_in_undo_group(&self) -> bool {
        self.session.is_in_undo_group()
    }

    /// Finds all UTF-16 matches for `needle` under `opts`.
    #[doc(hidden)]
    pub fn find_matches(&self, needle: &str, opts: &FindReplaceOptions) -> Vec<FindMatch> {
        self.session.find_matches(needle, opts)
    }

    /// Finds and replaces occurrences of `needle` with `replacement` in one undoable transaction.
    #[doc(hidden)]
    pub fn find_and_replace(
        &mut self,
        needle: &str,
        replacement: &str,
        opts: &FindReplaceOptions,
    ) -> Result<usize, Pgx2Diagnostic> {
        Ok(self.session.find_and_replace(needle, replacement, opts)?)
    }

    /// Toggles bullet or numbered list formatting on the paragraph at `paragraph_utf16_pos`.
    #[doc(hidden)]
    pub fn toggle_list(
        &mut self,
        paragraph_utf16_pos: Utf16Offset,
        kind: ListKind,
    ) -> Result<ListKind, Pgx2Diagnostic> {
        Ok(self.session.toggle_list(paragraph_utf16_pos, kind)?)
    }

    /// Increases list nesting level for the paragraph at `paragraph_utf16_pos`.
    #[doc(hidden)]
    pub fn indent_list(&mut self, paragraph_utf16_pos: Utf16Offset) -> Result<u32, Pgx2Diagnostic> {
        Ok(self.session.indent_list(paragraph_utf16_pos)?)
    }

    /// Decreases list nesting level for the paragraph at `paragraph_utf16_pos`.
    #[doc(hidden)]
    pub fn outdent_list(
        &mut self,
        paragraph_utf16_pos: Utf16Offset,
    ) -> Result<u32, Pgx2Diagnostic> {
        Ok(self.session.outdent_list(paragraph_utf16_pos)?)
    }

    /// Applies paragraph spacing and indent overrides to the paragraph at `paragraph_utf16_pos`.
    #[doc(hidden)]
    pub fn set_paragraph_spacing_and_indents(
        &mut self,
        paragraph_utf16_pos: Utf16Offset,
        spec: &ParagraphSpacingIndents,
    ) -> Result<ObjectId, Pgx2Diagnostic> {
        Ok(self
            .session
            .set_paragraph_spacing_and_indents(paragraph_utf16_pos, spec)?)
    }

    /// Attaches a comment to `[start, end)` and returns its highlight object ID.
    #[doc(hidden)]
    pub fn add_comment(
        &mut self,
        start: Utf16Offset,
        end: Utf16Offset,
        author_name: Option<&str>,
        comment_text: &str,
    ) -> Result<ObjectId, Pgx2Diagnostic> {
        Ok(self
            .session
            .add_comment(start, end, author_name, comment_text)?)
    }

    /// Deletes a comment by highlight object ID.
    #[doc(hidden)]
    pub fn delete_comment(&mut self, highlight_id: ObjectId) -> Result<bool, Pgx2Diagnostic> {
        Ok(self.session.delete_comment(highlight_id)?)
    }

    /// Marks a comment as resolved or unresolved by highlight object ID.
    #[doc(hidden)]
    pub fn resolve_comment(
        &mut self,
        highlight_id: ObjectId,
        resolved: bool,
    ) -> Result<bool, Pgx2Diagnostic> {
        Ok(self.session.resolve_comment(highlight_id, resolved)?)
    }

    /// Returns whether the comment referenced by `highlight_id` is resolved.
    #[doc(hidden)]
    pub fn is_comment_resolved(&mut self, highlight_id: ObjectId) -> Result<bool, Pgx2Diagnostic> {
        Ok(self.session.is_comment_resolved(highlight_id)?)
    }

    /// Enables or disables tracked-changes recording on subsequent text edits.
    #[doc(hidden)]
    pub fn set_track_changes_enabled(&mut self, enabled: bool) {
        self.session.set_track_changes_enabled(enabled);
    }

    /// Returns whether tracked-changes recording is currently enabled.
    #[doc(hidden)]
    pub fn is_track_changes_enabled(&self) -> bool {
        self.session.is_track_changes_enabled()
    }

    /// Accepts a single tracked change by its `change_id`.
    #[doc(hidden)]
    pub fn accept_tracked_change_at(
        &mut self,
        change_id: ObjectId,
    ) -> Result<bool, Pgx2Diagnostic> {
        Ok(self.session.accept_tracked_change_at(change_id)?)
    }

    /// Rejects a single tracked change by its `change_id`.
    #[doc(hidden)]
    pub fn reject_tracked_change_at(
        &mut self,
        change_id: ObjectId,
    ) -> Result<bool, Pgx2Diagnostic> {
        Ok(self.session.reject_tracked_change_at(change_id)?)
    }

    /// Inserts a blank row at `at_row` in table `table_idx`.
    #[doc(hidden)]
    pub fn table_insert_row(
        &mut self,
        table_idx: usize,
        at_row: u32,
    ) -> Result<(), Pgx2Diagnostic> {
        Ok(self.session.table_insert_row(table_idx, at_row)?)
    }

    /// Deletes row `row` from table `table_idx`.
    #[doc(hidden)]
    pub fn table_delete_row(&mut self, table_idx: usize, row: u32) -> Result<(), Pgx2Diagnostic> {
        Ok(self.session.table_delete_row(table_idx, row)?)
    }

    /// Inserts a blank column at `at_col` in table `table_idx`.
    #[doc(hidden)]
    pub fn table_insert_column(
        &mut self,
        table_idx: usize,
        at_col: u32,
    ) -> Result<(), Pgx2Diagnostic> {
        Ok(self.session.table_insert_column(table_idx, at_col)?)
    }

    /// Deletes column `col` from table `table_idx`.
    #[doc(hidden)]
    pub fn table_delete_column(
        &mut self,
        table_idx: usize,
        col: u32,
    ) -> Result<(), Pgx2Diagnostic> {
        Ok(self.session.table_delete_column(table_idx, col)?)
    }

    /// Merges cells in `[start_row..start_row+row_span, start_col..start_col+col_span)` of table `table_idx`.
    #[doc(hidden)]
    pub fn table_merge_cells(
        &mut self,
        table_idx: usize,
        start_row: u32,
        start_col: u32,
        row_span: u16,
        col_span: u16,
    ) -> Result<(), Pgx2Diagnostic> {
        Ok(self
            .session
            .table_merge_cells(table_idx, start_row, start_col, row_span, col_span)?)
    }

    /// Sets or clears a spreadsheet formula on `(row, col)` of table `table_idx`.
    #[doc(hidden)]
    pub fn table_set_cell_formula(
        &mut self,
        table_idx: usize,
        row: u32,
        col: u32,
        formula: Option<&str>,
    ) -> Result<(), Pgx2Diagnostic> {
        Ok(self
            .session
            .table_set_cell_formula(table_idx, row, col, formula)?)
    }

    /// Updates frame coordinates, dimensions, and optional rotation on a floating shape or drawable node.
    #[doc(hidden)]
    pub fn update_drawable_frame(
        &mut self,
        drawable_id: ObjectId,
        x_pt: f32,
        y_pt: f32,
        width_pt: f32,
        height_pt: f32,
        rotation_deg: Option<f32>,
    ) -> Result<bool, Pgx2Diagnostic> {
        Ok(self.session.update_drawable_frame(
            drawable_id,
            x_pt,
            y_pt,
            width_pt,
            height_pt,
            rotation_deg,
        )?)
    }

    /// Deletes a floating shape or drawable node.
    #[doc(hidden)]
    pub fn delete_drawable(&mut self, drawable_id: ObjectId) -> Result<bool, Pgx2Diagnostic> {
        Ok(self.session.delete_drawable(drawable_id)?)
    }

    /// Sets the Z-order of a floating shape or drawable node.
    #[doc(hidden)]
    pub fn set_drawable_z_order(
        &mut self,
        drawable_id: ObjectId,
        z_order: u32,
    ) -> Result<bool, Pgx2Diagnostic> {
        Ok(self.session.set_drawable_z_order(drawable_id, z_order)?)
    }

    /// Updates page setup dimensions, margins, and header/footer as an undoable edit.
    #[doc(hidden)]
    pub fn set_page_setup(&mut self, setup: PageSetup) -> Result<(), Pgx2Diagnostic> {
        Ok(self.session.set_page_setup(setup)?)
    }

    /// Updates footnote text for `footnote_number` as an undoable edit.
    #[doc(hidden)]
    pub fn update_footnote_text(
        &mut self,
        footnote_number: u32,
        new_text: &str,
    ) -> Result<(), Pgx2Diagnostic> {
        Ok(self
            .session
            .update_footnote_text(footnote_number, new_text)?)
    }

    /// Flushes edits and atomically writes the document as a `.pages/` directory bundle.
    pub fn save_package_dir_atomic(&mut self, dst: &Path) -> Result<(), Pgx2Diagnostic> {
        self.save_package_dir_atomic_with_budget(dst, &SecurityBudget::strict_default())
    }

    /// Flushes edits and atomically writes the document as a `.pages/` directory bundle under `budget`.
    #[doc(hidden)]
    pub fn save_package_dir_atomic_with_budget(
        &mut self,
        dst: &Path,
        budget: &SecurityBudget,
    ) -> Result<(), Pgx2Diagnostic> {
        budget.validate()?;
        self.session.flush_to_document()?;
        Ok(self
            .session
            .doc
            .package
            .save_package_dir_atomic_with_budget(dst, budget)?)
    }

    /// Renders page 1 and updates `preview.jpg` and/or `QuickLook/Thumbnail.jpg` in the package.
    ///
    /// Returns the number of JPEG preview entries written (`0`, `1`, or `2`). Fails closed when
    /// any encoded preview exceeds `opts.max_jpeg_bytes` or `budget`.
    #[cfg(feature = "raster")]
    #[doc(hidden)]
    pub fn refresh_preview_images(
        &mut self,
        opts: &SavePreviewOptions,
        budget: &SecurityBudget,
    ) -> Result<usize, Pgx2Diagnostic> {
        budget.validate()?;
        if !opts.write_preview && !opts.write_quicklook_thumbnail {
            return Ok(0);
        }
        let dpi_u16 = opts.render_dpi.clamp(36, 300);
        let dpi = match dpi_u16 {
            0..=83 => Dpi::Points72,
            84..=119 => Dpi::Css96,
            120..=215 => Dpi::Retina144,
            _ => Dpi::Print300,
        };
        let scene = self.paginate(dpi)?;
        let Some(first_page) = scene.pages.first() else {
            return Ok(0);
        };
        let raster_cfg = RasterConfig::with_dpi(dpi_u16 as u32)
            .with_force_procedural_glyphs(opts.force_procedural_glyphs);
        let (page_img, _) = render_page_scene_rgba(first_page, &raster_cfg, budget)?;
        let quality = opts.jpeg_quality.clamp(1, 100);
        let mut written = 0usize;

        if opts.write_preview {
            let jpeg = encode_bounded_preview_jpeg(
                &page_img,
                opts.preview_max_edge_px.clamp(64, 2048),
                quality,
                opts.max_jpeg_bytes,
                budget,
            )?;
            self.session
                .doc
                .package
                .raw_assets
                .insert("preview.jpg".to_string(), jpeg);
            written += 1;
        }
        if opts.write_quicklook_thumbnail {
            let jpeg = encode_bounded_preview_jpeg(
                &page_img,
                opts.thumbnail_max_edge_px.clamp(64, 1024),
                quality,
                opts.max_jpeg_bytes,
                budget,
            )?;
            self.session
                .doc
                .package
                .raw_assets
                .insert("QuickLook/Thumbnail.jpg".to_string(), jpeg);
            written += 1;
        }
        Ok(written)
    }

    /// Refreshes page-1 JPEG previews and returns the serialized `.pages` ZIP archive bytes.
    #[cfg(feature = "raster")]
    pub fn save_pages_bytes_with_preview(
        &mut self,
        opts: &SavePreviewOptions,
        budget: &SecurityBudget,
    ) -> Result<Vec<u8>, Pgx2Diagnostic> {
        self.refresh_preview_images(opts, budget)?;
        self.flush_and_save_pages_bytes()
    }

    /// Refreshes page-1 JPEG previews and atomically writes the `.pages/` directory bundle.
    #[cfg(feature = "raster")]
    #[doc(hidden)]
    pub fn save_package_dir_atomic_with_preview(
        &mut self,
        dst: &Path,
        opts: &SavePreviewOptions,
        budget: &SecurityBudget,
    ) -> Result<(), Pgx2Diagnostic> {
        self.refresh_preview_images(opts, budget)?;
        self.save_package_dir_atomic_with_budget(dst, budget)
    }

    #[cfg(feature = "crypto")]
    pub fn save_encrypted_pages_bytes(
        &mut self,
        password: &str,
        password_hint: Option<&str>,
    ) -> Result<Vec<u8>, Pgx2Diagnostic> {
        self.save_encrypted_pages_bytes_with_entropy(password, password_hint, &mut OsEntropy)
    }

    /// Saves an encrypted archive whose salts, IVs and nonces come from `entropy`.
    ///
    /// Hosts on targets without a std-only OS generator pass their own platform source here;
    /// a failing source aborts the save instead of weakening the encryption.
    #[cfg(feature = "crypto")]
    #[doc(hidden)]
    pub fn save_encrypted_pages_bytes_with_entropy(
        &mut self,
        password: &str,
        password_hint: Option<&str>,
        entropy: &mut dyn EntropySource,
    ) -> Result<Vec<u8>, Pgx2Diagnostic> {
        self.session.flush_to_document()?;
        let entries = self.session.doc.package.to_zip_entries()?;
        let budget = SecurityBudget::strict_default();
        let enc_entries = encrypt_zip_entries_with_entropy(
            &entries,
            password,
            password_hint,
            IWPV2_DEFAULT_ITERATIONS,
            entropy,
            &budget,
        )?;
        Ok(write_stored_zip(&enc_entries)?)
    }

    #[cfg(feature = "crypto")]
    #[doc(hidden)]
    pub fn save_encrypted_pages_bytes_with_options(
        &mut self,
        password: &str,
        password_hint: Option<&str>,
        iterations: u32,
        seed_entropy: &[u8; 32],
    ) -> Result<Vec<u8>, Pgx2Diagnostic> {
        self.session.flush_to_document()?;
        let entries = self.session.doc.package.to_zip_entries()?;
        let budget = SecurityBudget::strict_default();
        let enc_entries = encrypt_zip_entries_seeded(
            &entries,
            password,
            password_hint,
            iterations,
            seed_entropy,
            &budget,
        )?;
        Ok(write_stored_zip(&enc_entries)?)
    }

    #[cfg(feature = "legacy09")]
    #[doc(hidden)]
    pub fn export_pages09_xml(&mut self) -> Result<String, Pgx2Diagnostic> {
        self.session.flush_to_document()?;
        let doc09 = export_iwa_to_pages09(&mut self.session.doc)?;
        Ok(write_pages09_xml(&doc09))
    }

    #[cfg(feature = "legacy09")]
    #[doc(hidden)]
    pub fn export_pages09_zip_bytes(
        &mut self,
        compress_xml_gz: bool,
    ) -> Result<Vec<u8>, Pgx2Diagnostic> {
        self.session.flush_to_document()?;
        let doc09 = export_iwa_to_pages09(&mut self.session.doc)?;
        Ok(write_pages09_zip_bytes(&doc09, compress_xml_gz)?)
    }

    pub fn inspect_image_bytes(bytes: &[u8]) -> Result<ImageHeader, Pgx2Diagnostic> {
        let budget = SecurityBudget::strict_default();
        Ok(probe_image_header(bytes, &budget)?)
    }

    pub fn inspect_image_path(path: &Path) -> Result<ImageHeader, Pgx2Diagnostic> {
        let bytes = std::fs::read(path).map_err(|e| ContainerError::IoError(e.to_string()))?;
        Self::inspect_image_bytes(&bytes)
    }

    #[doc(hidden)]
    pub fn inspect_document_media(
        &mut self,
        include_previews: bool,
    ) -> Result<Vec<EmbeddedMediaAsset>, Pgx2Diagnostic> {
        self.session.flush_to_document()?;
        let budget = SecurityBudget::strict_default();
        Ok(self
            .session
            .doc
            .probe_all_media_headers(include_previews, &budget)?)
    }

    #[doc(hidden)]
    pub fn inspect_drawables(&mut self) -> Result<DrawableSceneLayer, Pgx2Diagnostic> {
        self.session.flush_to_document()?;
        let scene = self.session.doc.combined_drawable_scene()?;
        let budget = SecurityBudget::strict_default();
        scene.validate_budget(&budget)?;
        Ok(scene)
    }

    #[doc(hidden)]
    pub fn insert_drawable(&mut self, mut node: DrawableNode) -> Result<ObjectId, Pgx2Diagnostic> {
        if node.id.0 == 0 {
            node.id = self.session.doc.allocate_object_id()?;
        }
        let id = node.id;
        self.session.doc.upsert_drawable_node(node)?;
        Ok(id)
    }

    #[cfg(feature = "query")]
    #[doc(hidden)]
    pub fn explain_media_lazy_scan(
        &mut self,
        include_previews: bool,
        visible_assets: Vec<String>,
    ) -> PhysicalPlan {
        self.optimizer.optimize(
            &self.session.doc,
            &self.session.dirty_paragraphs,
            &LogicalPlan::MediaAssetMetadataQuery {
                include_previews,
                decode_visible_only: true,
                visible_assets,
            },
        )
    }

    #[cfg(feature = "query")]
    #[doc(hidden)]
    pub fn explain_contour_wrap_plan(
        &mut self,
        page_index: usize,
        line_queries: usize,
    ) -> Result<PhysicalPlan, Pgx2Diagnostic> {
        let scene = self.session.doc.combined_drawable_scene()?;
        let grid = scene.build_page_contour_wrap_grid(page_index as u32, &BTreeMap::new());
        Ok(self.optimizer.optimize(
            &self.session.doc,
            &self.session.dirty_paragraphs,
            &LogicalPlan::ContourWrapLayoutQuery {
                page_index,
                obstacle_count: grid.obstacle_count(),
                occupied_bands: grid.occupied_band_count(),
                pre_sliced_chords: grid.chord_entry_count(),
                line_queries,
            },
        ))
    }

    #[doc(hidden)]
    pub fn new_page_layout_a4(canvas_page_count: usize) -> Result<Self, Pgx2Diagnostic> {
        let doc = PagesDocument::new_page_layout_a4(canvas_page_count)?;
        Ok(Self::from_session_headless(EditorSession::new(doc)))
    }

    pub fn document_mode(&mut self) -> Result<DocumentMode, Pgx2Diagnostic> {
        Ok(self.session.doc.document_mode()?)
    }

    #[doc(hidden)]
    pub fn set_document_mode(&mut self, mode: DocumentMode) -> Result<(), Pgx2Diagnostic> {
        self.session.doc.set_document_mode(mode)?;
        Ok(())
    }

    #[doc(hidden)]
    pub fn facing_pages(&mut self) -> Result<FacingPagesSpec, Pgx2Diagnostic> {
        Ok(self.session.doc.facing_pages_spec()?)
    }

    #[doc(hidden)]
    pub fn set_facing_pages(&mut self, spec: FacingPagesSpec) -> Result<(), Pgx2Diagnostic> {
        self.session.doc.set_facing_pages_spec(&spec)?;
        Ok(())
    }

    #[doc(hidden)]
    pub fn configure_section_master<F: FnOnce(&mut SectionMasterSet)>(
        &mut self,
        section_index: usize,
        configure: F,
    ) -> Result<ObjectId, Pgx2Diagnostic> {
        let sections = self.session.doc.sections()?;
        let sec_id = sections
            .get(section_index)
            .map(|s| s.section_id)
            .unwrap_or(ObjectId(4));
        let mut masters = self.session.doc.section_masters()?;
        let mut master = masters.remove(&sec_id).unwrap_or_else(|| SectionMasterSet {
            section_id: sec_id,
            ..SectionMasterSet::default()
        });
        master.section_id = sec_id;
        configure(&mut master);
        Ok(self.session.doc.upsert_section_master(&master)?)
    }

    #[doc(hidden)]
    pub fn set_three_slot_header_footer(
        &mut self,
        section_index: usize,
        header: (&str, &str, &str),
        footer: (&str, &str, &str),
    ) -> Result<ObjectId, Pgx2Diagnostic> {
        self.configure_section_master(section_index, |m| {
            m.odd_recto_header =
                HeaderFooterTriad::from_three_strings(header.0, header.1, header.2);
            m.odd_recto_footer =
                HeaderFooterTriad::from_three_strings(footer.0, footer.1, footer.2);
        })
    }

    #[doc(hidden)]
    pub fn create_linked_text_thread(
        &mut self,
        color_tag: ThreadColorTag,
        story_text: &str,
        frame_specs: Vec<(u32, f32, f32, f32, f32)>,
    ) -> Result<u32, Pgx2Diagnostic> {
        let mut graph = self.session.doc.linked_thread_graph()?;
        if graph.archive_id.0 == 0 {
            graph.archive_id = self.session.doc.allocate_object_id()?;
        }
        let mut frames = Vec::with_capacity(frame_specs.len());
        for (ord, (page_idx, x, y, w, h)) in frame_specs.into_iter().enumerate() {
            let fid = self.session.doc.allocate_object_id()?;
            frames.push(LinkedTextFrame::new_box(
                fid, 0, ord as u32, color_tag, page_idx, x, y, w, h,
            ));
        }
        let st_id = self.session.doc.allocate_object_id()?;
        let tid = graph.create_thread(st_id, color_tag, story_text, frames);
        self.session.doc.set_linked_thread_graph(&graph)?;
        Ok(tid)
    }

    #[doc(hidden)]
    pub fn append_linked_frame(
        &mut self,
        thread_id: u32,
        page_index: u32,
        x_pt: f32,
        y_pt: f32,
        width_pt: f32,
        height_pt: f32,
    ) -> Result<ObjectId, Pgx2Diagnostic> {
        let mut graph = self.session.doc.linked_thread_graph()?;
        let fid = self.session.doc.allocate_object_id()?;
        let tag = graph
            .stories
            .get(&thread_id)
            .and_then(|_| {
                graph
                    .ordered_frames_for_thread(thread_id)
                    .first()
                    .map(|f| f.color_tag)
            })
            .unwrap_or(ThreadColorTag::Blue);
        let frame = LinkedTextFrame::new_box(
            fid, thread_id, 0, tag, page_index, x_pt, y_pt, width_pt, height_pt,
        );
        let _ = graph.append_frame_to_thread(thread_id, frame);
        self.session.doc.set_linked_thread_graph(&graph)?;
        Ok(fid)
    }

    #[doc(hidden)]
    pub fn insert_table_of_contents(
        &mut self,
        title: &str,
        scope: TocScope,
        canvas_box: Option<(u32, f32, f32, f32, f32)>,
    ) -> Result<ObjectId, Pgx2Diagnostic> {
        let tid = self.session.doc.allocate_object_id()?;
        let mut toc = match canvas_box {
            Some((page_idx, x, y, w, h)) => {
                TocDefinition::canvas_framed_toc(tid, title, page_idx, x, y, w, h)
            }
            None => TocDefinition::standard_document_toc(tid, title, 0),
        };
        toc.scope = scope;
        Ok(self.session.doc.upsert_toc_definition(&toc)?)
    }

    #[doc(hidden)]
    pub fn set_footnote_policy(
        &mut self,
        policy: FootnoteLayoutPolicy,
    ) -> Result<ObjectId, Pgx2Diagnostic> {
        Ok(self.session.doc.set_footnote_layout_policy(&policy)?)
    }

    #[doc(hidden)]
    pub fn set_paragraph_break_policy(
        &mut self,
        style_id: ObjectId,
        policy: ParagraphBreakPolicy,
    ) -> Result<bool, Pgx2Diagnostic> {
        Ok(self
            .session
            .doc
            .set_paragraph_break_policy(style_id, policy)?)
    }

    #[cfg(feature = "layout")]
    #[doc(hidden)]
    pub fn render_facing_spreads_svg(&mut self, dpi: Dpi) -> Result<String, Pgx2Diagnostic> {
        let scene = self.paginate(dpi)?;
        Ok(scene.render_facing_spreads_svg(dpi))
    }

    #[cfg(feature = "query")]
    #[doc(hidden)]
    pub fn incremental_page_svgs(
        &mut self,
        prev_page_svgs: &[String],
        prev_digests: &[u64],
        dpi: Dpi,
    ) -> Result<(Vec<String>, PageDirtyMask256, PhysicalPlan), Pgx2Diagnostic> {
        let (scene, _) = self.layout(dpi)?;
        let res = self.optimizer.execute_incremental_page_svgs(
            &self.session.doc,
            &self.session.dirty_paragraphs,
            prev_page_svgs,
            prev_digests,
            &scene,
            dpi,
        );
        Ok(res)
    }

    #[cfg(feature = "layout")]
    pub fn inspect_layout(&mut self, dpi: Dpi) -> Result<LayoutInspectionReport, Pgx2Diagnostic> {
        let mode = self.session.doc.document_mode()?;
        let facing = self.session.doc.facing_pages_spec()?;
        let sections = self.session.doc.sections()?;
        let graph = self.session.doc.linked_thread_graph()?;
        let tocs = self.session.doc.toc_definitions()?;
        let fn_policy = self.session.doc.footnote_layout_policy()?;
        let footnotes = self.session.doc.footnotes()?;
        let scene = self.paginate(dpi)?;
        let spread_plan = SpreadLayoutPlan::build(scene.pages.len(), &facing);
        let overflowing = scene
            .thread_layout
            .summaries
            .values()
            .filter(|s| s.is_overflowing)
            .count();

        Ok(LayoutInspectionReport {
            document_mode: mode,
            page_count: scene.pages.len(),
            section_count: sections.len(),
            facing_pages_enabled: facing.enabled,
            spread_count: spread_plan.slots.len(),
            linked_thread_count: graph.stories.len(),
            linked_frame_count: graph.frames.len(),
            overflowing_thread_count: overflowing,
            toc_count: tocs.len(),
            toc_entry_count: scene.toc_entries.len(),
            toc_passes_executed: scene.toc_report.passes_executed,
            toc_converged: scene.toc_report.converged,
            footnote_count: footnotes.len(),
            footnote_placement: fn_policy.placement,
            page_digests_fnv64: scene.page_digests_fnv64,
        })
    }

    #[cfg(feature = "calc")]
    #[doc(hidden)]
    pub fn evaluate_tables(&mut self) -> Result<(Vec<PagesTable>, RecalcStats), Pgx2Diagnostic> {
        self.session.flush_to_document()?;
        let budget = SecurityBudget::strict_default();
        Ok(self.session.doc.evaluate_all_tables(&budget)?)
    }

    #[cfg(all(feature = "calc", feature = "layout"))]
    pub fn inspect_tables(
        &mut self,
        evaluate: bool,
    ) -> Result<TableInspectionReport, Pgx2Diagnostic> {
        self.session.flush_to_document()?;
        let budget = SecurityBudget::strict_default();
        let (tables, recalc_stats) = if evaluate {
            self.session.doc.evaluate_all_tables(&budget)?
        } else {
            (self.session.doc.tables()?, RecalcStats::default())
        };
        let setup = self.session.doc.page_setup()?;
        let mut items = Vec::with_capacity(tables.len());
        for tbl in &tables {
            let plan = RichTablePaginatedPlan::build(tbl, &setup, 0.0, &budget)?;
            let packed = plan.sheet.pack_bnc_v5_tiles();
            let merge_count = tbl
                .cells
                .values()
                .filter(|c| c.row_span > 1 || c.col_span > 1)
                .count();
            items.push(TableInspectionItem {
                name: tbl.name.clone(),
                rows: tbl.rows,
                cols: tbl.cols,
                header_rows: tbl.header_rows,
                header_cols: tbl.ext.header_cols,
                footer_rows: tbl.ext.footer_rows,
                populated_cells: tbl.cells.len(),
                formula_cells: tbl.ext.formulas.len(),
                formatted_cells: tbl.ext.formats.len(),
                conditional_cells: tbl.ext.cond_rules.len(),
                merge_origins: merge_count,
                hidden_rows: tbl.ext.hidden_rows.len(),
                bnc_tile_count: packed.tiles.len(),
                page_slice_count: plan.slices.len(),
            });
        }
        Ok(TableInspectionReport {
            table_count: items.len(),
            builtin_function_count: pgx2_calc::builtin_function_count(),
            evaluated_formula_cells: recalc_stats.evaluated_cells,
            cycle_cells: recalc_stats.cycle_cells_detected,
            tables: items,
        })
    }

    #[cfg(feature = "layout")]
    #[doc(hidden)]
    pub fn render_rich_table_pages_svg(
        &mut self,
        dpi: Dpi,
        evaluate: bool,
    ) -> Result<Vec<(String, Vec<String>)>, Pgx2Diagnostic> {
        self.session.flush_to_document()?;
        let budget = SecurityBudget::strict_default();
        let tables = if evaluate {
            self.session.doc.evaluate_all_tables(&budget)?.0
        } else {
            self.session.doc.tables()?
        };
        let setup = self.session.doc.page_setup()?;
        let mut out = Vec::with_capacity(tables.len());
        for tbl in &tables {
            let plan = RichTablePaginatedPlan::build(tbl, &setup, 0.0, &budget)?;
            out.push((tbl.name.clone(), plan.render_all_pages_svg(dpi)));
        }
        Ok(out)
    }

    #[cfg(feature = "chart")]
    #[doc(hidden)]
    pub fn evaluate_charts(&mut self) -> Result<(Vec<PagesChart>, RecalcStats), Pgx2Diagnostic> {
        self.session.flush_to_document()?;
        let budget = SecurityBudget::strict_default();
        Ok(self.session.doc.evaluate_all_charts(&budget)?)
    }

    #[cfg(all(feature = "chart", feature = "query"))]
    pub fn inspect_charts(
        &mut self,
        evaluate: bool,
    ) -> Result<ChartInspectionReport, Pgx2Diagnostic> {
        self.session.flush_to_document()?;
        let budget = SecurityBudget::strict_default();
        let (charts, stats) = if evaluate {
            self.session.doc.evaluate_all_charts(&budget)?
        } else {
            (self.session.doc.charts()?, RecalcStats::default())
        };
        let mut items = Vec::with_capacity(charts.len());
        for ch in &charts {
            let (plan, _) = execute_memoized_chart_layout(
                &mut self.optimizer,
                &mut self.exec_memo,
                &self.session.doc,
                &self.session.dirty_paragraphs,
                &ch.spec,
                &budget,
            )?;
            let data_pts: usize = ch.spec.series.iter().map(|s| s.values.len()).sum();
            items.push(ChartInspectionItem {
                title: ch.spec.title.clone(),
                kind: ch.spec.kind,
                series_count: ch.spec.series.len(),
                category_count: ch.spec.categories.len(),
                total_data_points: data_pts,
                has_table_bindings: ch.spec.has_table_bindings(),
                primary_ticks: plan.primary_y_ticks.len(),
                secondary_ticks: plan.secondary_y_ticks.len(),
                trendline_count: plan.trendlines.len(),
                placed_label_count: plan.data_labels.len(),
                digest64: ch.spec.compute_digest().0,
            });
        }
        Ok(ChartInspectionReport {
            chart_count: items.len(),
            evaluated_formula_cells: stats.evaluated_cells,
            charts: items,
        })
    }

    #[cfg(all(feature = "chart", feature = "query"))]
    #[doc(hidden)]
    pub fn render_charts_svg(
        &mut self,
        dpi: Dpi,
        evaluate: bool,
    ) -> Result<Vec<(String, String)>, Pgx2Diagnostic> {
        self.session.flush_to_document()?;
        let budget = SecurityBudget::strict_default();
        let charts = if evaluate {
            self.session.doc.evaluate_all_charts(&budget)?.0
        } else {
            self.session.doc.charts()?
        };
        let mut out = Vec::with_capacity(charts.len());
        for ch in &charts {
            let (plan, _) = execute_memoized_chart_layout(
                &mut self.optimizer,
                &mut self.exec_memo,
                &self.session.doc,
                &self.session.dirty_paragraphs,
                &ch.spec,
                &budget,
            )?;
            let svg = render_chart_standalone_svg(&plan, dpi.ppi() as u32);
            out.push((ch.spec.title.clone(), svg));
        }
        Ok(out)
    }

    #[cfg(feature = "equation")]
    pub fn inspect_equations(&mut self) -> Result<EquationInspectionReport, Pgx2Diagnostic> {
        self.session.flush_to_document()?;
        let eqs = self.session.doc.equations()?;
        let mut items = Vec::with_capacity(eqs.len());
        for eq in &eqs {
            items.push(EquationInspectionItem {
                latex_source: eq.latex_source.clone(),
                display_mode: eq.display_mode,
                font_size_pt: eq.font_size_pt,
                width_pt: eq.width_pt,
                ascent_pt: eq.ascent_pt,
                descent_pt: eq.descent_pt,
                baseline_shift_pt: eq.baseline_shift_pt,
                has_mathml: !eq.mathml.is_empty(),
            });
        }
        Ok(EquationInspectionReport {
            equation_count: items.len(),
            symbol_table_entries: TEX_SYMBOL_TABLE.len(),
            equations: items,
        })
    }

    #[cfg(all(feature = "equation", feature = "layout"))]
    #[doc(hidden)]
    pub fn render_equation_latex_svg(
        latex: &str,
        font_size_pt: f32,
        display_mode: bool,
        dpi: Dpi,
    ) -> Result<(CompiledEquationBundle, String), Pgx2Diagnostic> {
        let budget = SecurityBudget::strict_default();
        let bundle =
            compile_latex_equation(latex, font_size_pt, display_mode, 0x0F17_2AFF, &budget)?;
        let svg = render_equation_standalone_svg(
            &bundle.typeset,
            Some(&bundle.latex_source),
            dpi.ppi() as u32,
        );
        Ok((bundle, svg))
    }

    #[cfg(feature = "raster")]
    #[doc(hidden)]
    pub fn render_page_rgba(
        &mut self,
        page_index: usize,
        dpi: Dpi,
    ) -> Result<(RasterImage, PageRasterStats), Pgx2Diagnostic> {
        let scene = self.paginate(dpi)?;
        let page = scene
            .pages
            .get(page_index)
            .ok_or(RasterError::PageOutOfRange {
                requested: page_index,
                total: scene.pages.len(),
            })?;
        let cfg = RasterConfig::with_dpi(dpi.ppi().max(36) as u32);
        let budget = SecurityBudget::strict_default();
        Ok(render_page_scene_rgba(page, &cfg, &budget)?)
    }

    #[cfg(all(feature = "raster", feature = "query"))]
    #[doc(hidden)]
    pub fn render_page_incremental_rgba(
        &mut self,
        page_index: usize,
        dpi: Dpi,
    ) -> Result<(RasterImage, PageRasterStats, PhysicalPlan), Pgx2Diagnostic> {
        let (scene, _) = self.layout(dpi)?;
        let page = scene
            .pages
            .get(page_index)
            .ok_or(RasterError::PageOutOfRange {
                requested: page_index,
                total: scene.pages.len(),
            })?;
        let exact_dpi = dpi.ppi().max(36) as u32;
        let cfg = RasterConfig::with_dpi(exact_dpi);
        let scale_q26 = (exact_dpi as f32) / (72.0 * 64.0);
        let exp_w = (((page.width.0 as f32) * scale_q26).round() as u32).max(1);
        let exp_h = (((page.height.0 as f32) * scale_q26).round() as u32).max(1);
        if let Some(fb) = self.exec_memo.page_raster_memo.get(&page_index) {
            if fb.canvas.dpi != exact_dpi || fb.canvas.width != exp_w || fb.canvas.height != exp_h {
                self.exec_memo.page_raster_memo.remove(&page_index);
            }
        }
        let budget = SecurityBudget::strict_default();
        Ok(execute_incremental_page_raster(
            &mut self.optimizer,
            &mut self.exec_memo,
            &self.session.doc,
            &self.session.dirty_paragraphs,
            page,
            &cfg,
            &budget,
        )?)
    }

    #[cfg(feature = "raster")]
    #[doc(hidden)]
    pub fn render_page_png_bytes(
        &mut self,
        page_index: usize,
        dpi: Dpi,
    ) -> Result<(Vec<u8>, PageRasterStats), Pgx2Diagnostic> {
        let (img, stats) = self.render_page_rgba(page_index, dpi)?;
        let ppi = dpi.ppi().max(36) as f32;
        let png = encode_png_rgba(
            img.width,
            img.height,
            &img.rgba,
            Some(PhysicalDpi::sanitized(ppi, ppi)),
        )?;
        Ok((png, stats))
    }

    #[cfg(feature = "raster")]
    #[doc(hidden)]
    pub fn render_all_pages_png_parallel(
        &mut self,
        dpi: Dpi,
    ) -> Result<Vec<(Vec<u8>, PageRasterStats)>, Pgx2Diagnostic> {
        let scene = self.paginate(dpi)?;
        let cfg = RasterConfig::with_dpi(dpi.ppi().max(36) as u32);
        let budget = SecurityBudget::strict_default();
        Ok(render_scene_pages_png_parallel(&scene, &cfg, &budget)?)
    }

    #[cfg(feature = "raster")]
    pub fn render_pages_png(
        &mut self,
        opts: &RenderOptions,
    ) -> Result<Vec<Vec<u8>>, Pgx2Diagnostic> {
        let budget = SecurityBudget::strict_default();
        if let Some(ref dir) = opts.font_dir {
            let mut reg = self.layout_cfg.font_registry.clone().unwrap_or_default();
            let _ = reg.load_font_dir(dir, &budget);
            self.layout_cfg.font_registry = Some(reg);
        } else if !opts.use_system_fonts {
            self.layout_cfg.font_registry = None;
            self.layout_cfg.shaping_face = None;
            self.layout_cfg.bold_shaping_face = None;
        }
        let dpi = match opts.dpi {
            0..=83 => Dpi::Points72,
            84..=119 => Dpi::Css96,
            120..=215 => Dpi::Retina144,
            _ => Dpi::Print300,
        };
        let scene = self.paginate(dpi)?;
        let cfg = opts.to_raster_config();
        let rendered = render_scene_pages_png_parallel(&scene, &cfg, &budget)?;
        Ok(rendered.into_iter().map(|(png, _)| png).collect())
    }

    /// Exports the active document directly to PDF 1.7 with caller-specified config and budget.
    #[cfg(feature = "pdf")]
    pub fn export_pdf_bytes_with_config(
        &mut self,
        cfg: &PdfExportConfig,
        budget: &SecurityBudget,
    ) -> Result<(Vec<u8>, PdfExportStats), Pgx2Diagnostic> {
        budget.validate()?;
        let scene = self.paginate(Dpi::Points72)?;
        let links = self.session.doc.hyperlinks().unwrap_or_default();
        Ok(pgx2_pdf::export_scene_to_pdf17(
            &scene, &links, cfg, budget,
        )?)
    }

    #[cfg(all(feature = "pdf", feature = "query"))]
    pub fn export_pdf_bytes(
        &mut self,
        title_override: Option<&str>,
    ) -> Result<(Vec<u8>, PdfExportStats, PhysicalPlan), Pgx2Diagnostic> {
        let (scene, _) = self.layout(Dpi::Points72)?;
        let links = self.session.doc.hyperlinks().unwrap_or_default();
        let mut cfg = PdfExportConfig::default();
        if let Some(title) = title_override {
            if !title.trim().is_empty() {
                cfg.title = title.trim().to_string();
            }
        }
        let budget = SecurityBudget::strict_default();
        Ok(execute_pdf_export_with_dedup(
            &mut self.optimizer,
            &self.session.doc,
            &self.session.dirty_paragraphs,
            &scene,
            &links,
            &cfg,
            &budget,
        )?)
    }

    #[cfg(feature = "pdf")]
    #[doc(hidden)]
    pub fn inspect_pdf_bytes(pdf_bytes: &[u8]) -> Result<Pdf17InspectionReport, Pgx2Diagnostic> {
        let budget = SecurityBudget::strict_default();
        Ok(Pdf17Inspector::inspect(pdf_bytes, &budget)?)
    }
}

#[cfg(feature = "raster")]
fn encode_bounded_preview_jpeg(
    img: &RasterImage,
    max_edge: u32,
    quality: u8,
    max_jpeg_bytes: usize,
    budget: &SecurityBudget,
) -> Result<Vec<u8>, Pgx2Diagnostic> {
    let max_dim = img.width.max(img.height).max(1);
    let (tw, th) = if max_dim > max_edge {
        let scale = (max_edge as f64) / (max_dim as f64);
        (
            ((img.width as f64 * scale).round() as u32).clamp(1, max_edge),
            ((img.height as f64 * scale).round() as u32).clamp(1, max_edge),
        )
    } else {
        (img.width.max(1), img.height.max(1))
    };
    let encoded = if tw != img.width || th != img.height {
        let resized = resample_rgba_image(img, tw, th, ResampleFilter::BoxArea)?;
        encode_jpeg_rgba(
            resized.width,
            resized.height,
            &resized.rgba,
            quality,
            Some(PhysicalDpi::sanitized(72.0, 72.0)),
        )?
    } else {
        encode_jpeg_rgba(
            img.width,
            img.height,
            &img.rgba,
            quality,
            Some(PhysicalDpi::sanitized(72.0, 72.0)),
        )?
    };
    if encoded.len() > max_jpeg_bytes {
        return Err(Pgx2Diagnostic::from(BudgetViolation::EntryBytesExceeded {
            actual: encoded.len(),
            limit: max_jpeg_bytes,
        }));
    }
    budget.check_entry_bytes(encoded.len())?;
    Ok(encoded)
}
