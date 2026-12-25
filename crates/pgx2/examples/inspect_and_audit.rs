#![forbid(unsafe_code)]

//! Inspects a built-in sample `.pages` archive, audits IWA archive object coverage,
//! checks write-loss diagnostics, and validates layout pagination.

use pgx2::{build_sample_pages_bytes, prelude::*};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let sample_bytes = build_sample_pages_bytes()?;
    let budget = SecurityBudget::strict_default();
    let mut editor = Editor::open_bytes_with_budget(&sample_bytes, &budget)?;

    let coverage = editor.audit_iwa_object_coverage()?;
    let layout = editor.inspect_layout(Dpi::Points72)?;
    let write_report = editor.save_pages_with_report()?;

    println!(
        "Sample: {} bytes | pages={} | IWA coverage={}/{} ({:.2}%, unknown_types={}) | write_warnings={}",
        write_report.bytes.len(),
        layout.page_count,
        coverage.known_objects,
        coverage.total_objects,
        coverage.coverage_pct(),
        coverage.unknown_types.len(),
        write_report.warnings.len(),
    );
    Ok(())
}
