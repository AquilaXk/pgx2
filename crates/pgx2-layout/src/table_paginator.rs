#![forbid(unsafe_code)]

use crate::Dpi;
use pgx2_contracts::{BudgetViolation, SecurityBudget};
use pgx2_model::{PageSetup, PagesTable};
use pgx2_table::{snap_pt_to_ppi, TablePageSlice, TableSheetModel};
use std::fmt::Write as _;

/// Represents `RichTablePaginatedPlan` (rich table paginated plan) in `table_paginator`.
#[derive(Debug, Clone)]
pub struct RichTablePaginatedPlan {
    pub table_name: String,
    pub sheet: TableSheetModel,
    pub slices: Vec<TablePageSlice>,
    pub page_width_pt: f32,
    pub page_height_pt: f32,
    pub content_origin_x_pt: f32,
    pub content_origin_y_pt: f32,
}

impl RichTablePaginatedPlan {
    /// Executes `build` on `RichTablePaginatedPlan`.
    pub fn build(
        table: &PagesTable,
        setup: &PageSetup,
        first_page_used_y_pt: f32,
        budget: &SecurityBudget,
    ) -> Result<Self, BudgetViolation> {
        let sheet = table.to_sheet_model(budget)?;
        let content_w =
            (setup.page_width_pt - setup.left_margin_pt - setup.right_margin_pt).max(72.0);
        let full_body_h =
            (setup.page_height_pt - setup.top_margin_pt - setup.bottom_margin_pt).max(72.0);
        let first_h = (full_body_h - first_page_used_y_pt.max(0.0)).max(64.0);
        let slices = sheet.slice_across_pages(first_h, full_body_h, content_w);

        Ok(Self {
            table_name: table.name.clone(),
            sheet,
            slices,
            page_width_pt: setup.page_width_pt,
            page_height_pt: setup.page_height_pt,
            content_origin_x_pt: setup.left_margin_pt,
            content_origin_y_pt: setup.top_margin_pt,
        })
    }

    /// Executes `render_page_slice_svg` on `RichTablePaginatedPlan`.
    pub fn render_page_slice_svg(&self, slice_index: usize, dpi: Dpi) -> Option<String> {
        let slice = self.slices.get(slice_index)?;
        let ppi = dpi.ppi() as u32;
        let scale = (ppi as f32) / 72.0;
        let px_w = (self.page_width_pt * scale).round() as u32;
        let px_h = (self.page_height_pt * scale).round() as u32;

        let mut svg = String::with_capacity(4096);
        let _ = writeln!(
            svg,
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"0 0 {:.2} {:.2}\" data-dpi=\"{}\" data-page=\"{}\">",
            px_w,
            px_h,
            self.page_width_pt,
            self.page_height_pt,
            ppi,
            slice_index + 1
        );
        let _ = writeln!(
            svg,
            "  <rect x=\"0\" y=\"0\" width=\"{:.2}\" height=\"{:.2}\" fill=\"#FFFFFF\"/>",
            self.page_width_pt, self.page_height_pt
        );
        let title_x = snap_pt_to_ppi(self.content_origin_x_pt, ppi);
        let title_y = snap_pt_to_ppi((self.content_origin_y_pt - 8.0).max(16.0), ppi);
        if !self.table_name.is_empty() {
            let _ = writeln!(
                svg,
                "  <text x=\"{:.2}\" y=\"{:.2}\" font-family=\"Helvetica Neue, Apple SD Gothic Neo, sans-serif\" font-size=\"10.5\" font-weight=\"600\" fill=\"#1E293B\">{}</text>",
                title_x,
                title_y,
                escape_xml(&self.table_name)
            );
        }
        let body_svg = self.sheet.render_slice_svg(
            slice,
            self.content_origin_x_pt,
            self.content_origin_y_pt,
            ppi,
        );
        svg.push_str(&body_svg);
        svg.push_str("</svg>\n");
        Some(svg)
    }

    /// Executes `render_all_pages_svg` on `RichTablePaginatedPlan`.
    pub fn render_all_pages_svg(&self, dpi: Dpi) -> Vec<String> {
        (0..self.slices.len())
            .filter_map(|i| self.render_page_slice_svg(i, dpi))
            .collect()
    }
}

fn escape_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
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

#[cfg(test)]
mod tests {
    use super::*;
    use pgx2_model::{CellAlign, TableCell, TableRichMetadata};
    use pgx2_table::{BorderStroke, CellBorderBox, CellDataFormat, NegativeNumberStyle};
    use pgx2_wire::ObjectId;
    use std::collections::BTreeMap;

    #[test]
    fn rich_table_paginator_emits_pixel_snapped_multipage_svgs() {
        let mut tbl = PagesTable {
            attachment_id: ObjectId(10),
            table_info_id: ObjectId(11),
            table_model_id: ObjectId(12),
            tile_id: ObjectId(13),
            string_table_id: ObjectId(14),
            anchor_utf16: 0,
            name: "분기 결산표".to_string(),
            rows: 45,
            cols: 3,
            header_rows: 1,
            repeat_header_rows: true,
            col_widths_pt: vec![160.0, 140.0, 140.0],
            default_row_height_pt: 24.0,
            cells: BTreeMap::new(),
            ext: TableRichMetadata::default(),
        };
        tbl.set_cell(0, 0, TableCell::header("부문", CellAlign::Auto));
        tbl.set_cell(0, 1, TableCell::header("매출", CellAlign::Right));
        tbl.set_cell(0, 2, TableCell::header("증감", CellAlign::Right));
        for r in 1..45 {
            tbl.set_cell(r, 0, TableCell::text(&format!("사업부 {}", r)));
            tbl.set_cell(r, 1, TableCell::number((r as f64) * 1250.0));
            tbl.set_data_format(
                r,
                1,
                CellDataFormat::Currency {
                    symbol: "₩".to_string(),
                    decimals: 0,
                    thousands_sep: true,
                    neg_style: NegativeNumberStyle::MinusSign,
                },
            );
        }
        tbl.set_merge_span(4, 0, 2, 1);
        tbl.set_cell_borders(
            0,
            0,
            CellBorderBox::all(BorderStroke::double(1.5, 0x1E29_3BFF)),
        );

        let plan = RichTablePaginatedPlan::build(
            &tbl,
            &PageSetup::default(),
            0.0,
            &SecurityBudget::strict_default(),
        )
        .unwrap();
        assert!(plan.slices.len() >= 2);
        for dpi in [Dpi::Points72, Dpi::Css96, Dpi::Retina144] {
            let pages = plan.render_all_pages_svg(dpi);
            assert_eq!(pages.len(), plan.slices.len());
            assert!(pages[0].contains("₩1,250"));
            assert!(pages[1].contains("부문"));
        }
    }
}
