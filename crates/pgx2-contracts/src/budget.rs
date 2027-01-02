#![forbid(unsafe_code)]

use std::fmt;

/// Encapsulated fail-closed security caps enforced across all untrusted input boundaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SecurityBudget {
    max_zip_entries: usize,
    max_entry_bytes: usize,
    max_total_bytes: usize,
    max_pbkdf2_iterations: u32,
    min_pbkdf2_iterations: u32,
    max_xml_depth: usize,
    max_xml_nodes: usize,
    max_xml_attributes_per_node: usize,
    max_idref_hops: usize,
    max_object_graph_nodes: usize,
    max_image_dimension_px: u32,
    max_image_pixels: u64,
    max_drawable_group_depth: usize,
    max_linked_frame_hops: usize,
    max_toc_fixedpoint_passes: usize,
    max_paginated_pages: usize,
    max_formula_ast_depth: usize,
    max_formula_eval_steps: usize,
    max_table_cells: usize,
    max_chart_data_points: usize,
    max_equation_ast_depth: usize,
    max_equation_nodes: usize,
    max_raster_framebuffer_pixels: u64,
    max_raster_path_segments: usize,
    max_pdf_objects: usize,
    max_interop_xml_depth: usize,
    max_interop_archive_entries: usize,
    max_corpus_posting_entries: usize,
}

impl Default for SecurityBudget {
    fn default() -> Self {
        Self::strict_default()
    }
}

impl SecurityBudget {
    pub const fn strict_default() -> Self {
        Self {
            max_zip_entries: 10_000,
            max_entry_bytes: 64 * 1024 * 1024,
            max_total_bytes: 256 * 1024 * 1024,
            max_pbkdf2_iterations: 2_000_000,
            min_pbkdf2_iterations: 1,
            max_xml_depth: 256,
            max_xml_nodes: 1_000_000,
            max_xml_attributes_per_node: 256,
            max_idref_hops: 32,
            max_object_graph_nodes: 500_000,
            max_image_dimension_px: 16_384,
            max_image_pixels: 67_108_864,
            max_drawable_group_depth: 64,
            max_linked_frame_hops: 512,
            max_toc_fixedpoint_passes: 4,
            max_paginated_pages: 16_384,
            max_formula_ast_depth: 128,
            max_formula_eval_steps: 250_000,
            max_table_cells: 262_144,
            max_chart_data_points: 65_536,
            max_equation_ast_depth: 96,
            max_equation_nodes: 8_192,
            max_raster_framebuffer_pixels: 16_777_216,
            max_raster_path_segments: 262_144,
            max_pdf_objects: 65_536,
            max_interop_xml_depth: 128,
            max_interop_archive_entries: 4_096,
            max_corpus_posting_entries: 4_000_000,
        }
    }

    pub const fn batch_corpus() -> Self {
        Self {
            max_zip_entries: 25_000,
            max_entry_bytes: 128 * 1024 * 1024,
            max_total_bytes: 512 * 1024 * 1024,
            max_pbkdf2_iterations: 5_000_000,
            min_pbkdf2_iterations: 1,
            max_xml_depth: 512,
            max_xml_nodes: 2_500_000,
            max_xml_attributes_per_node: 512,
            max_idref_hops: 64,
            max_object_graph_nodes: 1_000_000,
            max_image_dimension_px: 32_768,
            max_image_pixels: 134_217_728,
            max_drawable_group_depth: 128,
            max_linked_frame_hops: 2_048,
            max_toc_fixedpoint_passes: 8,
            max_paginated_pages: 65_536,
            max_formula_ast_depth: 256,
            max_formula_eval_steps: 1_000_000,
            max_table_cells: 1_048_576,
            max_chart_data_points: 262_144,
            max_equation_ast_depth: 192,
            max_equation_nodes: 32_768,
            max_raster_framebuffer_pixels: 67_108_864,
            max_raster_path_segments: 1_048_576,
            max_pdf_objects: 262_144,
            max_interop_xml_depth: 256,
            max_interop_archive_entries: 16_384,
            max_corpus_posting_entries: 16_000_000,
        }
    }

    /// Validates all internal consistency invariants on this budget.
    pub const fn validate(&self) -> Result<(), BudgetViolation> {
        if self.max_zip_entries == 0
            || self.max_entry_bytes == 0
            || self.max_total_bytes == 0
            || self.max_entry_bytes > self.max_total_bytes
        {
            return Err(BudgetViolation::InvalidBudgetConfiguration {
                field: "zip_bytes",
                detail:
                    "zip entry/byte limits must be non-zero with max_entry_bytes <= max_total_bytes",
            });
        }
        if self.min_pbkdf2_iterations == 0
            || self.max_pbkdf2_iterations < self.min_pbkdf2_iterations
        {
            return Err(BudgetViolation::InvalidBudgetConfiguration {
                field: "pbkdf2_iterations",
                detail: "PBKDF2 iteration bounds must satisfy 1 <= min <= max",
            });
        }
        if self.max_xml_depth == 0
            || self.max_xml_nodes == 0
            || self.max_xml_attributes_per_node == 0
            || self.max_idref_hops == 0
            || self.max_object_graph_nodes == 0
            || self.max_image_dimension_px == 0
            || self.max_image_pixels == 0
            || self.max_drawable_group_depth == 0
            || self.max_linked_frame_hops == 0
            || self.max_toc_fixedpoint_passes == 0
            || self.max_paginated_pages == 0
            || self.max_formula_ast_depth == 0
            || self.max_formula_eval_steps == 0
            || self.max_table_cells == 0
            || self.max_chart_data_points == 0
            || self.max_equation_ast_depth == 0
            || self.max_equation_nodes == 0
            || self.max_raster_framebuffer_pixels == 0
            || self.max_raster_path_segments == 0
            || self.max_pdf_objects == 0
            || self.max_interop_xml_depth == 0
            || self.max_interop_archive_entries == 0
            || self.max_corpus_posting_entries == 0
        {
            return Err(BudgetViolation::InvalidBudgetConfiguration {
                field: "limit",
                detail: "all security budget caps must be >= 1",
            });
        }
        Ok(())
    }

    #[doc(hidden)]
    pub const fn invalid_for_testing() -> Self {
        let mut b = Self::strict_default();
        b.max_zip_entries = 0;
        b.max_entry_bytes = b.max_total_bytes + 1;
        b
    }

    #[inline]
    pub const fn max_zip_entries(&self) -> usize {
        self.max_zip_entries
    }
    #[inline]
    pub const fn max_entry_bytes(&self) -> usize {
        self.max_entry_bytes
    }
    #[inline]
    pub const fn max_total_bytes(&self) -> usize {
        self.max_total_bytes
    }
    #[inline]
    pub const fn max_pbkdf2_iterations(&self) -> u32 {
        self.max_pbkdf2_iterations
    }
    #[inline]
    pub const fn min_pbkdf2_iterations(&self) -> u32 {
        self.min_pbkdf2_iterations
    }
    #[inline]
    pub const fn max_xml_depth(&self) -> usize {
        self.max_xml_depth
    }
    #[inline]
    pub const fn max_xml_nodes(&self) -> usize {
        self.max_xml_nodes
    }
    #[inline]
    pub const fn max_xml_attributes_per_node(&self) -> usize {
        self.max_xml_attributes_per_node
    }
    #[inline]
    pub const fn max_idref_hops(&self) -> usize {
        self.max_idref_hops
    }
    #[inline]
    pub const fn max_object_graph_nodes(&self) -> usize {
        self.max_object_graph_nodes
    }
    #[inline]
    pub const fn max_image_dimension_px(&self) -> u32 {
        self.max_image_dimension_px
    }
    #[inline]
    pub const fn max_image_pixels(&self) -> u64 {
        self.max_image_pixels
    }
    #[inline]
    pub const fn max_drawable_group_depth(&self) -> usize {
        self.max_drawable_group_depth
    }
    #[inline]
    pub const fn max_linked_frame_hops(&self) -> usize {
        self.max_linked_frame_hops
    }
    #[inline]
    pub const fn max_toc_fixedpoint_passes(&self) -> usize {
        self.max_toc_fixedpoint_passes
    }
    #[inline]
    pub const fn max_paginated_pages(&self) -> usize {
        self.max_paginated_pages
    }
    #[inline]
    pub const fn max_formula_ast_depth(&self) -> usize {
        self.max_formula_ast_depth
    }
    #[inline]
    pub const fn max_formula_eval_steps(&self) -> usize {
        self.max_formula_eval_steps
    }
    #[inline]
    pub const fn max_table_cells(&self) -> usize {
        self.max_table_cells
    }
    #[inline]
    pub const fn max_chart_data_points(&self) -> usize {
        self.max_chart_data_points
    }
    #[inline]
    pub const fn max_equation_ast_depth(&self) -> usize {
        self.max_equation_ast_depth
    }
    #[inline]
    pub const fn max_equation_nodes(&self) -> usize {
        self.max_equation_nodes
    }
    #[inline]
    pub const fn max_raster_framebuffer_pixels(&self) -> u64 {
        self.max_raster_framebuffer_pixels
    }
    #[inline]
    pub const fn max_raster_path_segments(&self) -> usize {
        self.max_raster_path_segments
    }
    #[inline]
    pub const fn max_pdf_objects(&self) -> usize {
        self.max_pdf_objects
    }
    #[inline]
    pub const fn max_interop_xml_depth(&self) -> usize {
        self.max_interop_xml_depth
    }
    #[inline]
    pub const fn max_interop_archive_entries(&self) -> usize {
        self.max_interop_archive_entries
    }
    #[inline]
    pub const fn max_corpus_posting_entries(&self) -> usize {
        self.max_corpus_posting_entries
    }

    #[doc(hidden)]
    pub fn try_with_max_zip_entries(mut self, limit: usize) -> Result<Self, BudgetViolation> {
        if limit == 0 {
            return Err(BudgetViolation::InvalidBudgetConfiguration {
                field: "max_zip_entries",
                detail: "must be >= 1",
            });
        }
        self.max_zip_entries = limit;
        Ok(self)
    }

    #[doc(hidden)]
    pub fn try_with_max_entry_bytes(mut self, limit: usize) -> Result<Self, BudgetViolation> {
        if limit == 0 {
            return Err(BudgetViolation::InvalidBudgetConfiguration {
                field: "max_entry_bytes",
                detail: "must be >= 1",
            });
        }
        self.max_entry_bytes = limit;
        if self.max_total_bytes < limit {
            self.max_total_bytes = limit;
        }
        Ok(self)
    }

    #[doc(hidden)]
    pub fn try_with_max_total_bytes(mut self, limit: usize) -> Result<Self, BudgetViolation> {
        if limit == 0 {
            return Err(BudgetViolation::InvalidBudgetConfiguration {
                field: "max_total_bytes",
                detail: "must be >= 1",
            });
        }
        self.max_total_bytes = limit;
        if self.max_entry_bytes > limit {
            self.max_entry_bytes = limit;
        }
        Ok(self)
    }

    #[doc(hidden)]
    pub fn try_with_pbkdf2_bounds(
        mut self,
        min_iterations: u32,
        max_iterations: u32,
    ) -> Result<Self, BudgetViolation> {
        if min_iterations == 0 || max_iterations < min_iterations {
            return Err(BudgetViolation::InvalidBudgetConfiguration {
                field: "pbkdf2_iterations",
                detail: "must satisfy 1 <= min <= max",
            });
        }
        self.min_pbkdf2_iterations = min_iterations;
        self.max_pbkdf2_iterations = max_iterations;
        Ok(self)
    }

    #[doc(hidden)]
    pub fn try_with_max_xml_depth(mut self, limit: usize) -> Result<Self, BudgetViolation> {
        if limit == 0 {
            return Err(BudgetViolation::InvalidBudgetConfiguration {
                field: "max_xml_depth",
                detail: "must be >= 1",
            });
        }
        self.max_xml_depth = limit;
        Ok(self)
    }

    #[doc(hidden)]
    pub fn try_with_max_xml_nodes(mut self, limit: usize) -> Result<Self, BudgetViolation> {
        if limit == 0 {
            return Err(BudgetViolation::InvalidBudgetConfiguration {
                field: "max_xml_nodes",
                detail: "must be >= 1",
            });
        }
        self.max_xml_nodes = limit;
        Ok(self)
    }

    #[doc(hidden)]
    pub fn try_with_max_xml_attributes_per_node(
        mut self,
        limit: usize,
    ) -> Result<Self, BudgetViolation> {
        if limit == 0 {
            return Err(BudgetViolation::InvalidBudgetConfiguration {
                field: "max_xml_attributes_per_node",
                detail: "must be >= 1",
            });
        }
        self.max_xml_attributes_per_node = limit;
        Ok(self)
    }

    #[doc(hidden)]
    pub fn try_with_max_idref_hops(mut self, limit: usize) -> Result<Self, BudgetViolation> {
        if limit == 0 {
            return Err(BudgetViolation::InvalidBudgetConfiguration {
                field: "max_idref_hops",
                detail: "must be >= 1",
            });
        }
        self.max_idref_hops = limit;
        Ok(self)
    }

    #[doc(hidden)]
    pub fn try_with_max_object_graph_nodes(
        mut self,
        limit: usize,
    ) -> Result<Self, BudgetViolation> {
        if limit == 0 {
            return Err(BudgetViolation::InvalidBudgetConfiguration {
                field: "max_object_graph_nodes",
                detail: "must be >= 1",
            });
        }
        self.max_object_graph_nodes = limit;
        Ok(self)
    }

    #[doc(hidden)]
    pub fn try_with_max_image_dimension_px(mut self, limit: u32) -> Result<Self, BudgetViolation> {
        if limit == 0 {
            return Err(BudgetViolation::InvalidBudgetConfiguration {
                field: "max_image_dimension_px",
                detail: "must be >= 1",
            });
        }
        self.max_image_dimension_px = limit;
        Ok(self)
    }

    #[doc(hidden)]
    pub fn try_with_max_image_pixels(mut self, limit: u64) -> Result<Self, BudgetViolation> {
        if limit == 0 {
            return Err(BudgetViolation::InvalidBudgetConfiguration {
                field: "max_image_pixels",
                detail: "must be >= 1",
            });
        }
        self.max_image_pixels = limit;
        Ok(self)
    }

    #[doc(hidden)]
    pub fn try_with_max_drawable_group_depth(
        mut self,
        limit: usize,
    ) -> Result<Self, BudgetViolation> {
        if limit == 0 {
            return Err(BudgetViolation::InvalidBudgetConfiguration {
                field: "max_drawable_group_depth",
                detail: "must be >= 1",
            });
        }
        self.max_drawable_group_depth = limit;
        Ok(self)
    }

    #[doc(hidden)]
    pub fn try_with_max_linked_frame_hops(mut self, limit: usize) -> Result<Self, BudgetViolation> {
        if limit == 0 {
            return Err(BudgetViolation::InvalidBudgetConfiguration {
                field: "max_linked_frame_hops",
                detail: "must be >= 1",
            });
        }
        self.max_linked_frame_hops = limit;
        Ok(self)
    }

    #[doc(hidden)]
    pub fn try_with_max_toc_fixedpoint_passes(
        mut self,
        limit: usize,
    ) -> Result<Self, BudgetViolation> {
        if limit == 0 {
            return Err(BudgetViolation::InvalidBudgetConfiguration {
                field: "max_toc_fixedpoint_passes",
                detail: "must be >= 1",
            });
        }
        self.max_toc_fixedpoint_passes = limit;
        Ok(self)
    }

    #[doc(hidden)]
    pub fn try_with_max_paginated_pages(mut self, limit: usize) -> Result<Self, BudgetViolation> {
        if limit == 0 {
            return Err(BudgetViolation::InvalidBudgetConfiguration {
                field: "max_paginated_pages",
                detail: "must be >= 1",
            });
        }
        self.max_paginated_pages = limit;
        Ok(self)
    }

    #[doc(hidden)]
    pub fn try_with_max_formula_ast_depth(mut self, limit: usize) -> Result<Self, BudgetViolation> {
        if limit == 0 {
            return Err(BudgetViolation::InvalidBudgetConfiguration {
                field: "max_formula_ast_depth",
                detail: "must be >= 1",
            });
        }
        self.max_formula_ast_depth = limit;
        Ok(self)
    }

    #[doc(hidden)]
    pub fn try_with_max_formula_eval_steps(
        mut self,
        limit: usize,
    ) -> Result<Self, BudgetViolation> {
        if limit == 0 {
            return Err(BudgetViolation::InvalidBudgetConfiguration {
                field: "max_formula_eval_steps",
                detail: "must be >= 1",
            });
        }
        self.max_formula_eval_steps = limit;
        Ok(self)
    }

    #[doc(hidden)]
    pub fn try_with_max_table_cells(mut self, limit: usize) -> Result<Self, BudgetViolation> {
        if limit == 0 {
            return Err(BudgetViolation::InvalidBudgetConfiguration {
                field: "max_table_cells",
                detail: "must be >= 1",
            });
        }
        self.max_table_cells = limit;
        Ok(self)
    }

    #[doc(hidden)]
    pub fn try_with_max_chart_data_points(mut self, limit: usize) -> Result<Self, BudgetViolation> {
        if limit == 0 {
            return Err(BudgetViolation::InvalidBudgetConfiguration {
                field: "max_chart_data_points",
                detail: "must be >= 1",
            });
        }
        self.max_chart_data_points = limit;
        Ok(self)
    }

    #[doc(hidden)]
    pub fn try_with_max_equation_ast_depth(
        mut self,
        limit: usize,
    ) -> Result<Self, BudgetViolation> {
        if limit == 0 {
            return Err(BudgetViolation::InvalidBudgetConfiguration {
                field: "max_equation_ast_depth",
                detail: "must be >= 1",
            });
        }
        self.max_equation_ast_depth = limit;
        Ok(self)
    }

    #[doc(hidden)]
    pub fn try_with_max_equation_nodes(mut self, limit: usize) -> Result<Self, BudgetViolation> {
        if limit == 0 {
            return Err(BudgetViolation::InvalidBudgetConfiguration {
                field: "max_equation_nodes",
                detail: "must be >= 1",
            });
        }
        self.max_equation_nodes = limit;
        Ok(self)
    }

    #[doc(hidden)]
    pub fn try_with_max_raster_framebuffer_pixels(
        mut self,
        limit: u64,
    ) -> Result<Self, BudgetViolation> {
        if limit == 0 {
            return Err(BudgetViolation::InvalidBudgetConfiguration {
                field: "max_raster_framebuffer_pixels",
                detail: "must be >= 1",
            });
        }
        self.max_raster_framebuffer_pixels = limit;
        Ok(self)
    }

    #[doc(hidden)]
    pub fn try_with_max_raster_path_segments(
        mut self,
        limit: usize,
    ) -> Result<Self, BudgetViolation> {
        if limit == 0 {
            return Err(BudgetViolation::InvalidBudgetConfiguration {
                field: "max_raster_path_segments",
                detail: "must be >= 1",
            });
        }
        self.max_raster_path_segments = limit;
        Ok(self)
    }

    #[doc(hidden)]
    pub fn try_with_max_pdf_objects(mut self, limit: usize) -> Result<Self, BudgetViolation> {
        if limit == 0 {
            return Err(BudgetViolation::InvalidBudgetConfiguration {
                field: "max_pdf_objects",
                detail: "must be >= 1",
            });
        }
        self.max_pdf_objects = limit;
        Ok(self)
    }

    #[doc(hidden)]
    pub fn try_with_max_interop_xml_depth(mut self, limit: usize) -> Result<Self, BudgetViolation> {
        if limit == 0 {
            return Err(BudgetViolation::InvalidBudgetConfiguration {
                field: "max_interop_xml_depth",
                detail: "must be >= 1",
            });
        }
        self.max_interop_xml_depth = limit;
        Ok(self)
    }

    #[doc(hidden)]
    pub fn try_with_max_interop_archive_entries(
        mut self,
        limit: usize,
    ) -> Result<Self, BudgetViolation> {
        if limit == 0 {
            return Err(BudgetViolation::InvalidBudgetConfiguration {
                field: "max_interop_archive_entries",
                detail: "must be >= 1",
            });
        }
        self.max_interop_archive_entries = limit;
        Ok(self)
    }

    #[doc(hidden)]
    pub fn try_with_max_corpus_posting_entries(
        mut self,
        limit: usize,
    ) -> Result<Self, BudgetViolation> {
        if limit == 0 {
            return Err(BudgetViolation::InvalidBudgetConfiguration {
                field: "max_corpus_posting_entries",
                detail: "must be >= 1",
            });
        }
        self.max_corpus_posting_entries = limit;
        Ok(self)
    }

    /// Clamped builder helpers preserving all `SecurityBudget` invariants (`>= 1`, `entry <= total`, `min <= max`).
    pub const fn with_max_zip_entries(mut self, limit: usize) -> Self {
        self.max_zip_entries = if limit == 0 { 1 } else { limit };
        self
    }

    pub const fn with_max_entry_bytes(mut self, limit: usize) -> Self {
        let v = if limit == 0 { 1 } else { limit };
        self.max_entry_bytes = v;
        if self.max_total_bytes < v {
            self.max_total_bytes = v;
        }
        self
    }

    pub const fn with_max_total_bytes(mut self, limit: usize) -> Self {
        let v = if limit == 0 { 1 } else { limit };
        self.max_total_bytes = v;
        if self.max_entry_bytes > v {
            self.max_entry_bytes = v;
        }
        self
    }

    pub const fn with_max_pbkdf2_iterations(mut self, limit: u32) -> Self {
        let v = if limit == 0 { 1 } else { limit };
        self.max_pbkdf2_iterations = v;
        if self.min_pbkdf2_iterations > v {
            self.min_pbkdf2_iterations = v;
        }
        self
    }

    pub const fn with_max_xml_depth(mut self, limit: usize) -> Self {
        self.max_xml_depth = if limit == 0 { 1 } else { limit };
        self
    }

    pub const fn with_max_xml_nodes(mut self, limit: usize) -> Self {
        self.max_xml_nodes = if limit == 0 { 1 } else { limit };
        self
    }

    pub const fn with_max_xml_attributes_per_node(mut self, limit: usize) -> Self {
        self.max_xml_attributes_per_node = if limit == 0 { 1 } else { limit };
        self
    }

    pub const fn with_max_idref_hops(mut self, limit: usize) -> Self {
        self.max_idref_hops = if limit == 0 { 1 } else { limit };
        self
    }

    pub const fn with_max_image_dimension_px(mut self, limit: u32) -> Self {
        self.max_image_dimension_px = if limit == 0 { 1 } else { limit };
        self
    }

    pub const fn with_max_image_pixels(mut self, limit: u64) -> Self {
        self.max_image_pixels = if limit == 0 { 1 } else { limit };
        self
    }

    pub const fn with_max_drawable_group_depth(mut self, limit: usize) -> Self {
        self.max_drawable_group_depth = if limit == 0 { 1 } else { limit };
        self
    }

    pub const fn with_max_linked_frame_hops(mut self, limit: usize) -> Self {
        self.max_linked_frame_hops = if limit == 0 { 1 } else { limit };
        self
    }

    pub const fn with_max_toc_fixedpoint_passes(mut self, limit: usize) -> Self {
        self.max_toc_fixedpoint_passes = if limit == 0 { 1 } else { limit };
        self
    }

    pub const fn with_max_paginated_pages(mut self, limit: usize) -> Self {
        self.max_paginated_pages = if limit == 0 { 1 } else { limit };
        self
    }

    pub const fn with_max_formula_ast_depth(mut self, limit: usize) -> Self {
        self.max_formula_ast_depth = if limit == 0 { 1 } else { limit };
        self
    }

    pub const fn with_max_formula_eval_steps(mut self, limit: usize) -> Self {
        self.max_formula_eval_steps = if limit == 0 { 1 } else { limit };
        self
    }

    pub const fn with_max_table_cells(mut self, limit: usize) -> Self {
        self.max_table_cells = if limit == 0 { 1 } else { limit };
        self
    }

    pub const fn with_max_chart_data_points(mut self, limit: usize) -> Self {
        self.max_chart_data_points = if limit == 0 { 1 } else { limit };
        self
    }

    pub const fn with_max_equation_ast_depth(mut self, limit: usize) -> Self {
        self.max_equation_ast_depth = if limit == 0 { 1 } else { limit };
        self
    }

    pub const fn with_max_equation_nodes(mut self, limit: usize) -> Self {
        self.max_equation_nodes = if limit == 0 { 1 } else { limit };
        self
    }

    pub const fn with_max_raster_framebuffer_pixels(mut self, limit: u64) -> Self {
        self.max_raster_framebuffer_pixels = if limit == 0 { 1 } else { limit };
        self
    }

    pub const fn with_max_raster_path_segments(mut self, limit: usize) -> Self {
        self.max_raster_path_segments = if limit == 0 { 1 } else { limit };
        self
    }

    pub const fn with_max_pdf_objects(mut self, limit: usize) -> Self {
        self.max_pdf_objects = if limit == 0 { 1 } else { limit };
        self
    }

    pub const fn with_max_interop_xml_depth(mut self, limit: usize) -> Self {
        self.max_interop_xml_depth = if limit == 0 { 1 } else { limit };
        self
    }

    pub const fn with_max_interop_archive_entries(mut self, limit: usize) -> Self {
        self.max_interop_archive_entries = if limit == 0 { 1 } else { limit };
        self
    }

    pub const fn with_max_corpus_posting_entries(mut self, limit: usize) -> Self {
        self.max_corpus_posting_entries = if limit == 0 { 1 } else { limit };
        self
    }

    #[inline]
    #[doc(hidden)]
    pub fn check_zip_entry_count(&self, count: usize) -> Result<(), BudgetViolation> {
        if count > self.max_zip_entries {
            return Err(BudgetViolation::ZipEntryCountExceeded {
                actual: count,
                limit: self.max_zip_entries,
            });
        }
        Ok(())
    }

    #[inline]
    #[doc(hidden)]
    pub fn check_entry_bytes(&self, bytes: usize) -> Result<(), BudgetViolation> {
        if bytes > self.max_entry_bytes {
            return Err(BudgetViolation::EntryBytesExceeded {
                actual: bytes,
                limit: self.max_entry_bytes,
            });
        }
        Ok(())
    }

    #[inline]
    #[doc(hidden)]
    pub fn check_total_bytes(&self, total: usize) -> Result<(), BudgetViolation> {
        if total > self.max_total_bytes {
            return Err(BudgetViolation::TotalBytesExceeded {
                actual: total,
                limit: self.max_total_bytes,
            });
        }
        Ok(())
    }

    #[inline]
    #[doc(hidden)]
    pub fn check_pbkdf2_iterations(&self, iterations: u32) -> Result<(), BudgetViolation> {
        if iterations < self.min_pbkdf2_iterations || iterations > self.max_pbkdf2_iterations {
            return Err(BudgetViolation::Pbkdf2IterationsOutOfBounds {
                actual: iterations,
                min: self.min_pbkdf2_iterations,
                max: self.max_pbkdf2_iterations,
            });
        }
        Ok(())
    }

    #[inline]
    #[doc(hidden)]
    pub fn check_xml_depth(&self, depth: usize) -> Result<(), BudgetViolation> {
        if depth > self.max_xml_depth {
            return Err(BudgetViolation::XmlDepthExceeded {
                actual: depth,
                limit: self.max_xml_depth,
            });
        }
        Ok(())
    }

    #[inline]
    #[doc(hidden)]
    pub fn check_xml_nodes(&self, nodes: usize) -> Result<(), BudgetViolation> {
        if nodes > self.max_xml_nodes {
            return Err(BudgetViolation::XmlNodeLimitExceeded {
                actual: nodes,
                limit: self.max_xml_nodes,
            });
        }
        Ok(())
    }

    #[inline]
    #[doc(hidden)]
    pub fn check_xml_attributes(&self, count: usize) -> Result<(), BudgetViolation> {
        if count > self.max_xml_attributes_per_node {
            return Err(BudgetViolation::XmlAttributeLimitExceeded {
                actual: count,
                limit: self.max_xml_attributes_per_node,
            });
        }
        Ok(())
    }

    #[inline]
    #[doc(hidden)]
    pub fn check_idref_hops(&self, hops: usize) -> Result<(), BudgetViolation> {
        if hops > self.max_idref_hops {
            return Err(BudgetViolation::IdRefCycleOrDepthExceeded {
                actual: hops,
                limit: self.max_idref_hops,
            });
        }
        Ok(())
    }

    #[inline]
    #[doc(hidden)]
    pub fn check_image_dimensions(&self, width: u32, height: u32) -> Result<(), BudgetViolation> {
        if width == 0
            || height == 0
            || width > self.max_image_dimension_px
            || height > self.max_image_dimension_px
        {
            return Err(BudgetViolation::ImageDimensionOutOfBounds {
                width,
                height,
                limit: self.max_image_dimension_px,
            });
        }
        let pixels = (width as u64).saturating_mul(height as u64);
        if pixels > self.max_image_pixels {
            return Err(BudgetViolation::ImagePixelBudgetExceeded {
                pixels,
                limit: self.max_image_pixels,
            });
        }
        Ok(())
    }

    #[inline]
    #[doc(hidden)]
    pub fn check_drawable_group_depth(&self, depth: usize) -> Result<(), BudgetViolation> {
        if depth > self.max_drawable_group_depth {
            return Err(BudgetViolation::DrawableGroupDepthExceeded {
                actual: depth,
                limit: self.max_drawable_group_depth,
            });
        }
        Ok(())
    }

    #[inline]
    #[doc(hidden)]
    pub fn check_linked_frame_hops(&self, hops: usize) -> Result<(), BudgetViolation> {
        if hops > self.max_linked_frame_hops {
            return Err(BudgetViolation::LinkedFrameHopsExceeded {
                actual: hops,
                limit: self.max_linked_frame_hops,
            });
        }
        Ok(())
    }

    #[inline]
    #[doc(hidden)]
    pub fn check_toc_fixedpoint_passes(&self, passes: usize) -> Result<(), BudgetViolation> {
        if passes == 0 || passes > self.max_toc_fixedpoint_passes {
            return Err(BudgetViolation::TocFixedPointPassesExceeded {
                actual: passes,
                limit: self.max_toc_fixedpoint_passes,
            });
        }
        Ok(())
    }

    #[inline]
    #[doc(hidden)]
    pub fn check_paginated_pages(&self, pages: usize) -> Result<(), BudgetViolation> {
        if pages > self.max_paginated_pages {
            return Err(BudgetViolation::PaginatedPageLimitExceeded {
                actual: pages,
                limit: self.max_paginated_pages,
            });
        }
        Ok(())
    }

    #[inline]
    #[doc(hidden)]
    pub fn check_formula_ast_depth(&self, depth: usize) -> Result<(), BudgetViolation> {
        if depth > self.max_formula_ast_depth {
            return Err(BudgetViolation::FormulaAstDepthExceeded {
                actual: depth,
                limit: self.max_formula_ast_depth,
            });
        }
        Ok(())
    }

    #[inline]
    #[doc(hidden)]
    pub fn check_formula_eval_steps(&self, steps: usize) -> Result<(), BudgetViolation> {
        if steps > self.max_formula_eval_steps {
            return Err(BudgetViolation::FormulaEvalStepsExceeded {
                actual: steps,
                limit: self.max_formula_eval_steps,
            });
        }
        Ok(())
    }

    #[inline]
    #[doc(hidden)]
    pub fn check_table_cells(&self, rows: u32, cols: u32) -> Result<(), BudgetViolation> {
        let total = (rows as usize).saturating_mul(cols as usize);
        if total > self.max_table_cells {
            return Err(BudgetViolation::TableCellBudgetExceeded {
                rows,
                cols,
                limit: self.max_table_cells,
            });
        }
        Ok(())
    }

    #[inline]
    #[doc(hidden)]
    pub fn check_chart_data_points(&self, points: usize) -> Result<(), BudgetViolation> {
        if points > self.max_chart_data_points {
            return Err(BudgetViolation::ChartDataPointBudgetExceeded {
                actual: points,
                limit: self.max_chart_data_points,
            });
        }
        Ok(())
    }

    #[inline]
    #[doc(hidden)]
    pub fn check_equation_ast_depth(&self, depth: usize) -> Result<(), BudgetViolation> {
        if depth > self.max_equation_ast_depth {
            return Err(BudgetViolation::EquationAstDepthExceeded {
                actual: depth,
                limit: self.max_equation_ast_depth,
            });
        }
        Ok(())
    }

    #[inline]
    #[doc(hidden)]
    pub fn check_equation_nodes(&self, nodes: usize) -> Result<(), BudgetViolation> {
        if nodes > self.max_equation_nodes {
            return Err(BudgetViolation::EquationNodeBudgetExceeded {
                actual: nodes,
                limit: self.max_equation_nodes,
            });
        }
        Ok(())
    }

    #[inline]
    #[doc(hidden)]
    pub fn check_raster_framebuffer(&self, width: u32, height: u32) -> Result<(), BudgetViolation> {
        let pixels = (width as u64).saturating_mul(height as u64);
        if width == 0 || height == 0 || pixels > self.max_raster_framebuffer_pixels {
            return Err(BudgetViolation::RasterFramebufferBudgetExceeded {
                width,
                height,
                pixels,
                limit: self.max_raster_framebuffer_pixels,
            });
        }
        Ok(())
    }

    #[inline]
    #[doc(hidden)]
    pub fn check_raster_path_segments(&self, segments: usize) -> Result<(), BudgetViolation> {
        if segments > self.max_raster_path_segments {
            return Err(BudgetViolation::RasterPathSegmentsExceeded {
                actual: segments,
                limit: self.max_raster_path_segments,
            });
        }
        Ok(())
    }

    #[inline]
    #[doc(hidden)]
    pub fn check_pdf_objects(&self, objects: usize) -> Result<(), BudgetViolation> {
        if objects > self.max_pdf_objects {
            return Err(BudgetViolation::PdfObjectCountExceeded {
                actual: objects,
                limit: self.max_pdf_objects,
            });
        }
        Ok(())
    }

    #[inline]
    #[doc(hidden)]
    pub fn check_interop_xml_depth(&self, depth: usize) -> Result<(), BudgetViolation> {
        if depth > self.max_interop_xml_depth {
            return Err(BudgetViolation::InteropXmlDepthExceeded {
                actual: depth,
                limit: self.max_interop_xml_depth,
            });
        }
        Ok(())
    }

    #[inline]
    #[doc(hidden)]
    pub fn check_interop_archive_entries(&self, entries: usize) -> Result<(), BudgetViolation> {
        if entries > self.max_interop_archive_entries {
            return Err(BudgetViolation::InteropArchiveEntriesExceeded {
                actual: entries,
                limit: self.max_interop_archive_entries,
            });
        }
        Ok(())
    }

    #[inline]
    #[doc(hidden)]
    pub fn check_corpus_posting_entries(&self, postings: usize) -> Result<(), BudgetViolation> {
        if postings > self.max_corpus_posting_entries {
            return Err(BudgetViolation::CorpusQueryPostingListExceeded {
                actual: postings,
                limit: self.max_corpus_posting_entries,
            });
        }
        Ok(())
    }

    /// Checks an object-graph node or reference count against `max_object_graph_nodes`.
    #[doc(hidden)]
    pub fn check_object_graph_nodes(&self, nodes: usize) -> Result<(), BudgetViolation> {
        if nodes > self.max_object_graph_nodes {
            return Err(BudgetViolation::IdRefCycleOrDepthExceeded {
                actual: nodes,
                limit: self.max_object_graph_nodes,
            });
        }
        Ok(())
    }
}

#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BudgetViolation {
    ZipEntryCountExceeded {
        actual: usize,
        limit: usize,
    },
    EntryBytesExceeded {
        actual: usize,
        limit: usize,
    },
    TotalBytesExceeded {
        actual: usize,
        limit: usize,
    },
    Pbkdf2IterationsOutOfBounds {
        actual: u32,
        min: u32,
        max: u32,
    },
    XmlDepthExceeded {
        actual: usize,
        limit: usize,
    },
    XmlNodeLimitExceeded {
        actual: usize,
        limit: usize,
    },
    XmlAttributeLimitExceeded {
        actual: usize,
        limit: usize,
    },
    IdRefCycleOrDepthExceeded {
        actual: usize,
        limit: usize,
    },
    ImageDimensionOutOfBounds {
        width: u32,
        height: u32,
        limit: u32,
    },
    ImagePixelBudgetExceeded {
        pixels: u64,
        limit: u64,
    },
    DrawableGroupDepthExceeded {
        actual: usize,
        limit: usize,
    },
    LinkedFrameHopsExceeded {
        actual: usize,
        limit: usize,
    },
    TocFixedPointPassesExceeded {
        actual: usize,
        limit: usize,
    },
    PaginatedPageLimitExceeded {
        actual: usize,
        limit: usize,
    },
    FormulaAstDepthExceeded {
        actual: usize,
        limit: usize,
    },
    FormulaEvalStepsExceeded {
        actual: usize,
        limit: usize,
    },
    TableCellBudgetExceeded {
        rows: u32,
        cols: u32,
        limit: usize,
    },
    ChartDataPointBudgetExceeded {
        actual: usize,
        limit: usize,
    },
    EquationAstDepthExceeded {
        actual: usize,
        limit: usize,
    },
    EquationNodeBudgetExceeded {
        actual: usize,
        limit: usize,
    },
    RasterFramebufferBudgetExceeded {
        width: u32,
        height: u32,
        pixels: u64,
        limit: u64,
    },
    RasterPathSegmentsExceeded {
        actual: usize,
        limit: usize,
    },
    PdfObjectCountExceeded {
        actual: usize,
        limit: usize,
    },
    InteropXmlDepthExceeded {
        actual: usize,
        limit: usize,
    },
    InteropArchiveEntriesExceeded {
        actual: usize,
        limit: usize,
    },
    CorpusQueryPostingListExceeded {
        actual: usize,
        limit: usize,
    },
    InvalidBudgetConfiguration {
        field: &'static str,
        detail: &'static str,
    },
}

impl BudgetViolation {
    pub const fn code(&self) -> &'static str {
        match self {
            BudgetViolation::ZipEntryCountExceeded { .. } => "PGX2-B001",
            BudgetViolation::EntryBytesExceeded { .. } => "PGX2-B002",
            BudgetViolation::TotalBytesExceeded { .. } => "PGX2-B003",
            BudgetViolation::Pbkdf2IterationsOutOfBounds { .. } => "PGX2-B004",
            BudgetViolation::XmlDepthExceeded { .. } => "PGX2-B005",
            BudgetViolation::XmlNodeLimitExceeded { .. } => "PGX2-B006",
            BudgetViolation::XmlAttributeLimitExceeded { .. } => "PGX2-B007",
            BudgetViolation::IdRefCycleOrDepthExceeded { .. } => "PGX2-B008",
            BudgetViolation::ImageDimensionOutOfBounds { .. } => "PGX2-B009",
            BudgetViolation::ImagePixelBudgetExceeded { .. } => "PGX2-B010",
            BudgetViolation::DrawableGroupDepthExceeded { .. } => "PGX2-B011",
            BudgetViolation::LinkedFrameHopsExceeded { .. } => "PGX2-B012",
            BudgetViolation::TocFixedPointPassesExceeded { .. } => "PGX2-B013",
            BudgetViolation::PaginatedPageLimitExceeded { .. } => "PGX2-B014",
            BudgetViolation::FormulaAstDepthExceeded { .. } => "PGX2-B015",
            BudgetViolation::FormulaEvalStepsExceeded { .. } => "PGX2-B016",
            BudgetViolation::TableCellBudgetExceeded { .. } => "PGX2-B017",
            BudgetViolation::ChartDataPointBudgetExceeded { .. } => "PGX2-B018",
            BudgetViolation::EquationAstDepthExceeded { .. } => "PGX2-B019",
            BudgetViolation::EquationNodeBudgetExceeded { .. } => "PGX2-B020",
            BudgetViolation::RasterFramebufferBudgetExceeded { .. } => "PGX2-B021",
            BudgetViolation::RasterPathSegmentsExceeded { .. } => "PGX2-B022",
            BudgetViolation::PdfObjectCountExceeded { .. } => "PGX2-B023",
            BudgetViolation::InteropXmlDepthExceeded { .. } => "PGX2-B024",
            BudgetViolation::InteropArchiveEntriesExceeded { .. } => "PGX2-B025",
            BudgetViolation::CorpusQueryPostingListExceeded { .. } => "PGX2-B026",
            BudgetViolation::InvalidBudgetConfiguration { .. } => "PGX2-B027",
        }
    }
}

impl fmt::Display for BudgetViolation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BudgetViolation::ZipEntryCountExceeded { actual, limit } => {
                write!(
                    f,
                    "[{}] zip entry count {} exceeds limit {}",
                    self.code(),
                    actual,
                    limit
                )
            }
            BudgetViolation::EntryBytesExceeded { actual, limit } => {
                write!(
                    f,
                    "[{}] entry byte size {} exceeds limit {}",
                    self.code(),
                    actual,
                    limit
                )
            }
            BudgetViolation::TotalBytesExceeded { actual, limit } => {
                write!(
                    f,
                    "[{}] total decompressed size {} exceeds limit {}",
                    self.code(),
                    actual,
                    limit
                )
            }
            BudgetViolation::Pbkdf2IterationsOutOfBounds { actual, min, max } => {
                write!(
                    f,
                    "[{}] PBKDF2 iteration count {} outside [{}..={}]",
                    self.code(),
                    actual,
                    min,
                    max
                )
            }
            BudgetViolation::XmlDepthExceeded { actual, limit } => {
                write!(
                    f,
                    "[{}] XML nesting depth {} exceeds limit {}",
                    self.code(),
                    actual,
                    limit
                )
            }
            BudgetViolation::XmlNodeLimitExceeded { actual, limit } => {
                write!(
                    f,
                    "[{}] XML arena node count {} exceeds limit {}",
                    self.code(),
                    actual,
                    limit
                )
            }
            BudgetViolation::XmlAttributeLimitExceeded { actual, limit } => {
                write!(
                    f,
                    "[{}] XML attribute count {} exceeds limit {}",
                    self.code(),
                    actual,
                    limit
                )
            }
            BudgetViolation::IdRefCycleOrDepthExceeded { actual, limit } => {
                write!(
                    f,
                    "[{}] IDREF hop count {} exceeds limit {}",
                    self.code(),
                    actual,
                    limit
                )
            }
            BudgetViolation::ImageDimensionOutOfBounds {
                width,
                height,
                limit,
            } => {
                write!(
                    f,
                    "[{}] image dimensions {}x{} outside [1..={}]",
                    self.code(),
                    width,
                    height,
                    limit
                )
            }
            BudgetViolation::ImagePixelBudgetExceeded { pixels, limit } => {
                write!(
                    f,
                    "[{}] decoded image pixels {} exceeds budget {}",
                    self.code(),
                    pixels,
                    limit
                )
            }
            BudgetViolation::DrawableGroupDepthExceeded { actual, limit } => {
                write!(
                    f,
                    "[{}] drawable group nesting depth {} exceeds limit {}",
                    self.code(),
                    actual,
                    limit
                )
            }
            BudgetViolation::LinkedFrameHopsExceeded { actual, limit } => {
                write!(
                    f,
                    "[{}] linked text frame hops {} exceeds limit {}",
                    self.code(),
                    actual,
                    limit
                )
            }
            BudgetViolation::TocFixedPointPassesExceeded { actual, limit } => {
                write!(
                    f,
                    "[{}] TOC fixed-point pagination passes {} outside [1..={}]",
                    self.code(),
                    actual,
                    limit
                )
            }
            BudgetViolation::PaginatedPageLimitExceeded { actual, limit } => {
                write!(
                    f,
                    "[{}] paginated page count {} exceeds limit {}",
                    self.code(),
                    actual,
                    limit
                )
            }
            BudgetViolation::FormulaAstDepthExceeded { actual, limit } => {
                write!(
                    f,
                    "[{}] formula AST nesting depth {} exceeds limit {}",
                    self.code(),
                    actual,
                    limit
                )
            }
            BudgetViolation::FormulaEvalStepsExceeded { actual, limit } => {
                write!(
                    f,
                    "[{}] formula evaluation steps {} exceeds limit {}",
                    self.code(),
                    actual,
                    limit
                )
            }
            BudgetViolation::TableCellBudgetExceeded { rows, cols, limit } => {
                write!(
                    f,
                    "[{}] table grid {}x{} exceeds cell limit {}",
                    self.code(),
                    rows,
                    cols,
                    limit
                )
            }
            BudgetViolation::ChartDataPointBudgetExceeded { actual, limit } => {
                write!(
                    f,
                    "[{}] chart data point count {} exceeds limit {}",
                    self.code(),
                    actual,
                    limit
                )
            }
            BudgetViolation::EquationAstDepthExceeded { actual, limit } => {
                write!(
                    f,
                    "[{}] equation AST nesting depth {} exceeds limit {}",
                    self.code(),
                    actual,
                    limit
                )
            }
            BudgetViolation::EquationNodeBudgetExceeded { actual, limit } => {
                write!(
                    f,
                    "[{}] equation AST node count {} exceeds limit {}",
                    self.code(),
                    actual,
                    limit
                )
            }
            BudgetViolation::RasterFramebufferBudgetExceeded {
                width,
                height,
                pixels,
                limit,
            } => {
                write!(
                    f,
                    "[{}] raster framebuffer {}x{} ({} pixels) exceeds budget {}",
                    self.code(),
                    width,
                    height,
                    pixels,
                    limit
                )
            }
            BudgetViolation::RasterPathSegmentsExceeded { actual, limit } => {
                write!(
                    f,
                    "[{}] raster flattened path segments {} exceeds limit {}",
                    self.code(),
                    actual,
                    limit
                )
            }
            BudgetViolation::PdfObjectCountExceeded { actual, limit } => {
                write!(
                    f,
                    "[{}] PDF indirect object count {} exceeds limit {}",
                    self.code(),
                    actual,
                    limit
                )
            }
            BudgetViolation::InteropXmlDepthExceeded { actual, limit } => {
                write!(
                    f,
                    "[{}] interop XML/XHTML nesting depth {} exceeds limit {}",
                    self.code(),
                    actual,
                    limit
                )
            }
            BudgetViolation::InteropArchiveEntriesExceeded { actual, limit } => {
                write!(
                    f,
                    "[{}] interop OPC/OCF archive entries {} exceeds limit {}",
                    self.code(),
                    actual,
                    limit
                )
            }
            BudgetViolation::CorpusQueryPostingListExceeded { actual, limit } => {
                write!(
                    f,
                    "[{}] corpus inverted-index postings {} exceeds limit {}",
                    self.code(),
                    actual,
                    limit
                )
            }
            BudgetViolation::InvalidBudgetConfiguration { field, detail } => {
                write!(
                    f,
                    "[{}] invalid security budget '{}': {}",
                    self.code(),
                    field,
                    detail
                )
            }
        }
    }
}

impl std::error::Error for BudgetViolation {}

#[cfg(test)]
mod budget_encapsulation_tests {
    use super::*;

    #[test]
    fn all_accessors_and_default_profiles_validate_cleanly() {
        let strict = SecurityBudget::strict_default();
        let batch = SecurityBudget::batch_corpus();
        assert!(strict.validate().is_ok());
        assert!(batch.validate().is_ok());
        assert!(batch.max_zip_entries() > strict.max_zip_entries());
        assert!(batch.max_entry_bytes() > strict.max_entry_bytes());
        assert!(batch.max_total_bytes() > strict.max_total_bytes());
        assert!(batch.max_pbkdf2_iterations() >= strict.max_pbkdf2_iterations());
        assert!(strict.min_pbkdf2_iterations() >= 1);
        assert!(batch.max_xml_depth() > strict.max_xml_depth());
        assert!(batch.max_xml_nodes() > strict.max_xml_nodes());
        assert!(batch.max_xml_attributes_per_node() > strict.max_xml_attributes_per_node());
        assert!(batch.max_idref_hops() > strict.max_idref_hops());
        assert!(batch.max_object_graph_nodes() > strict.max_object_graph_nodes());
        assert!(batch.max_image_dimension_px() > strict.max_image_dimension_px());
        assert!(batch.max_image_pixels() > strict.max_image_pixels());
        assert!(batch.max_drawable_group_depth() > strict.max_drawable_group_depth());
        assert!(batch.max_linked_frame_hops() > strict.max_linked_frame_hops());
        assert!(batch.max_toc_fixedpoint_passes() >= strict.max_toc_fixedpoint_passes());
        assert!(batch.max_paginated_pages() > strict.max_paginated_pages());
        assert!(batch.max_formula_ast_depth() > strict.max_formula_ast_depth());
        assert!(batch.max_formula_eval_steps() > strict.max_formula_eval_steps());
        assert!(batch.max_table_cells() > strict.max_table_cells());
        assert!(batch.max_chart_data_points() > strict.max_chart_data_points());
        assert!(batch.max_equation_ast_depth() > strict.max_equation_ast_depth());
        assert!(batch.max_equation_nodes() > strict.max_equation_nodes());
        assert!(batch.max_raster_framebuffer_pixels() > strict.max_raster_framebuffer_pixels());
        assert!(batch.max_raster_path_segments() > strict.max_raster_path_segments());
        assert!(batch.max_pdf_objects() > strict.max_pdf_objects());
        assert!(batch.max_interop_xml_depth() > strict.max_interop_xml_depth());
        assert!(batch.max_interop_archive_entries() > strict.max_interop_archive_entries());
        assert!(batch.max_corpus_posting_entries() > strict.max_corpus_posting_entries());
    }

    #[test]
    fn validate_rejects_corrupt_invariants_fail_closed() {
        let mut bad_zip = SecurityBudget::strict_default();
        bad_zip.max_entry_bytes = bad_zip.max_total_bytes + 1;
        let e1 = bad_zip.validate().unwrap_err();
        assert_eq!(e1.code(), "PGX2-B027");
        assert!(e1.to_string().contains("zip_bytes"));

        let mut bad_pbkdf = SecurityBudget::strict_default();
        bad_pbkdf.min_pbkdf2_iterations = bad_pbkdf.max_pbkdf2_iterations + 1;
        let e2 = bad_pbkdf.validate().unwrap_err();
        assert_eq!(e2.code(), "PGX2-B027");
        assert!(e2.to_string().contains("pbkdf2_iterations"));

        let mut bad_limit = SecurityBudget::strict_default();
        bad_limit.max_pdf_objects = 0;
        let e3 = bad_limit.validate().unwrap_err();
        assert_eq!(e3.code(), "PGX2-B027");
        assert!(e3.to_string().contains("limit"));
    }

    #[test]
    fn all_try_with_builders_accept_valid_and_reject_zero() {
        let b = SecurityBudget::strict_default();
        assert!(b.try_with_max_zip_entries(0).is_err());
        assert!(b.try_with_max_entry_bytes(0).is_err());
        assert!(b.try_with_max_total_bytes(0).is_err());
        assert!(b.try_with_pbkdf2_bounds(0, 10).is_err());
        assert!(b.try_with_pbkdf2_bounds(20, 10).is_err());
        assert!(b.try_with_max_xml_depth(0).is_err());
        assert!(b.try_with_max_xml_nodes(0).is_err());
        assert!(b.try_with_max_xml_attributes_per_node(0).is_err());
        assert!(b.try_with_max_idref_hops(0).is_err());
        assert!(b.try_with_max_object_graph_nodes(0).is_err());
        assert!(b.try_with_max_image_dimension_px(0).is_err());
        assert!(b.try_with_max_image_pixels(0).is_err());
        assert!(b.try_with_max_drawable_group_depth(0).is_err());
        assert!(b.try_with_max_linked_frame_hops(0).is_err());
        assert!(b.try_with_max_toc_fixedpoint_passes(0).is_err());
        assert!(b.try_with_max_paginated_pages(0).is_err());
        assert!(b.try_with_max_formula_ast_depth(0).is_err());
        assert!(b.try_with_max_formula_eval_steps(0).is_err());
        assert!(b.try_with_max_table_cells(0).is_err());
        assert!(b.try_with_max_chart_data_points(0).is_err());
        assert!(b.try_with_max_equation_ast_depth(0).is_err());
        assert!(b.try_with_max_equation_nodes(0).is_err());
        assert!(b.try_with_max_raster_framebuffer_pixels(0).is_err());
        assert!(b.try_with_max_raster_path_segments(0).is_err());
        assert!(b.try_with_max_pdf_objects(0).is_err());
        assert!(b.try_with_max_interop_xml_depth(0).is_err());
        assert!(b.try_with_max_interop_archive_entries(0).is_err());
        assert!(b.try_with_max_corpus_posting_entries(0).is_err());

        let configured = b
            .try_with_max_zip_entries(10)
            .unwrap()
            .try_with_max_total_bytes(512)
            .unwrap()
            .try_with_max_entry_bytes(1024)
            .unwrap()
            .try_with_pbkdf2_bounds(50, 500)
            .unwrap()
            .try_with_max_xml_depth(12)
            .unwrap()
            .try_with_max_xml_nodes(34)
            .unwrap()
            .try_with_max_xml_attributes_per_node(16)
            .unwrap()
            .try_with_max_idref_hops(5)
            .unwrap()
            .try_with_max_object_graph_nodes(99)
            .unwrap()
            .try_with_max_image_dimension_px(128)
            .unwrap()
            .try_with_max_image_pixels(16_384)
            .unwrap()
            .try_with_max_drawable_group_depth(7)
            .unwrap()
            .try_with_max_linked_frame_hops(8)
            .unwrap()
            .try_with_max_toc_fixedpoint_passes(3)
            .unwrap()
            .try_with_max_paginated_pages(9)
            .unwrap()
            .try_with_max_formula_ast_depth(11)
            .unwrap()
            .try_with_max_formula_eval_steps(120)
            .unwrap()
            .try_with_max_table_cells(200)
            .unwrap()
            .try_with_max_chart_data_points(300)
            .unwrap()
            .try_with_max_equation_ast_depth(13)
            .unwrap()
            .try_with_max_equation_nodes(140)
            .unwrap()
            .try_with_max_raster_framebuffer_pixels(4096)
            .unwrap()
            .try_with_max_raster_path_segments(500)
            .unwrap()
            .try_with_max_pdf_objects(600)
            .unwrap()
            .try_with_max_interop_xml_depth(14)
            .unwrap()
            .try_with_max_interop_archive_entries(15)
            .unwrap()
            .try_with_max_corpus_posting_entries(700)
            .unwrap();
        assert!(configured.validate().is_ok());
        assert_eq!(configured.max_entry_bytes(), 1024);
        assert_eq!(configured.max_total_bytes(), 1024);
        assert_eq!(configured.min_pbkdf2_iterations(), 50);
        assert_eq!(configured.max_pbkdf2_iterations(), 500);
        assert_eq!(configured.max_corpus_posting_entries(), 700);
    }

    #[test]
    fn all_clamped_with_builders_preserve_invariants_at_zero_and_positive() {
        let clamped_zero = SecurityBudget::strict_default()
            .try_with_pbkdf2_bounds(100, 1000)
            .unwrap()
            .with_max_zip_entries(0)
            .with_max_total_bytes(0)
            .with_max_entry_bytes(0)
            .with_max_pbkdf2_iterations(0)
            .with_max_xml_depth(0)
            .with_max_xml_nodes(0)
            .with_max_xml_attributes_per_node(0)
            .with_max_idref_hops(0)
            .with_max_image_dimension_px(0)
            .with_max_image_pixels(0)
            .with_max_drawable_group_depth(0)
            .with_max_linked_frame_hops(0)
            .with_max_toc_fixedpoint_passes(0)
            .with_max_paginated_pages(0)
            .with_max_formula_ast_depth(0)
            .with_max_formula_eval_steps(0)
            .with_max_table_cells(0)
            .with_max_chart_data_points(0)
            .with_max_equation_ast_depth(0)
            .with_max_equation_nodes(0)
            .with_max_raster_framebuffer_pixels(0)
            .with_max_raster_path_segments(0)
            .with_max_pdf_objects(0)
            .with_max_interop_xml_depth(0)
            .with_max_interop_archive_entries(0)
            .with_max_corpus_posting_entries(0);
        assert!(clamped_zero.validate().is_ok());
        assert_eq!(clamped_zero.max_zip_entries(), 1);
        assert_eq!(clamped_zero.max_entry_bytes(), 1);
        assert_eq!(clamped_zero.max_total_bytes(), 1);
        assert_eq!(clamped_zero.min_pbkdf2_iterations(), 1);
        assert_eq!(clamped_zero.max_pbkdf2_iterations(), 1);

        let raised = clamped_zero
            .with_max_entry_bytes(2048)
            .with_max_pbkdf2_iterations(500)
            .with_max_zip_entries(22)
            .with_max_xml_depth(23)
            .with_max_xml_nodes(24)
            .with_max_xml_attributes_per_node(25)
            .with_max_idref_hops(26)
            .with_max_image_dimension_px(27)
            .with_max_image_pixels(28)
            .with_max_drawable_group_depth(29)
            .with_max_linked_frame_hops(30)
            .with_max_toc_fixedpoint_passes(31)
            .with_max_paginated_pages(32)
            .with_max_formula_ast_depth(33)
            .with_max_formula_eval_steps(34)
            .with_max_table_cells(35)
            .with_max_chart_data_points(36)
            .with_max_equation_ast_depth(37)
            .with_max_equation_nodes(38)
            .with_max_raster_framebuffer_pixels(39)
            .with_max_raster_path_segments(40)
            .with_max_pdf_objects(41)
            .with_max_interop_xml_depth(42)
            .with_max_interop_archive_entries(43)
            .with_max_corpus_posting_entries(44);
        assert!(raised.validate().is_ok());
        assert_eq!(raised.max_entry_bytes(), 2048);
        assert_eq!(raised.max_total_bytes(), 2048);
        assert_eq!(raised.max_corpus_posting_entries(), 44);
    }
}
