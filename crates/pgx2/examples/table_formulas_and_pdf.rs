#![forbid(unsafe_code)]

//! Authors a `.pages` document with a formula-backed table and LaTeX equation,
//! recalculates formulas, and exports a deterministic ISO 32000-1 PDF 1.7 file.

use pgx2::prelude::*;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut editor = PagesBuilder::a4_korean()
        .heading1("Financial Ledger & Equation Export")
        .table(2, |t| {
            t.name("RevenueSummary")
                .header_row(&[("Category", CellAlign::Auto), ("Amount", CellAlign::Right)])
                .row_cells(vec![TableCell::text("Core"), TableCell::number(1200.0)])
                .row_cells(vec![TableCell::text("WASM"), TableCell::number(850.0)])
                .row_cells(vec![TableCell::text("Total"), TableCell::number(0.0)])
                .formula(3, 1, "=SUM(B2:B3)");
        })
        .display_equation(r"\int_0^\infty e^{-x^2}\,dx = \frac{\sqrt{\pi}}{2}", 14.0)
        .build_editor()?;

    let tables = editor.inspect_tables(true)?;
    let equations = editor.inspect_equations()?;
    let (pdf_a, stats, _) = editor.export_pdf_bytes(Some("Ledger"))?;
    let (pdf_b, _, _) = editor.export_pdf_bytes(Some("Ledger"))?;

    println!(
        "Evaluated {} formula cell(s), {} equation(s), exported {} PDF page(s) ({} bytes, byte-identical={}).",
        tables.evaluated_formula_cells,
        equations.equation_count,
        stats.page_count,
        pdf_a.len(),
        pdf_a == pdf_b,
    );
    Ok(())
}
