#![forbid(unsafe_code)]

//! Quickstart example: build a multilingual `.pages` document, save it, reopen with
//! `SecurityBudget`, and rasterize every page to PNG bytes in memory.

use pgx2::prelude::*;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut editor = PagesBuilder::a4_korean()
        .header_footer("pgx2 Example Report", "Page {page} / {pages}")
        .heading1("Pure-Rust IWA (.pages) Quickstart")
        .paragraph("Deterministic typography with 한글, English, and emoji.")
        .callout(
            "Zero-3P Guarantee",
            "Built with zero external Cargo dependencies and #![forbid(unsafe_code)].",
        )
        .build_editor()?;

    let archive_bytes = editor.flush_and_save_pages_bytes()?;
    let budget = SecurityBudget::strict_default();
    let mut reopened = Editor::open_bytes_with_budget(&archive_bytes, &budget)?;
    let png_pages = reopened.render_pages_png(
        &RenderOptions::default()
            .with_dpi(72)
            .with_procedural_fallback(true),
    )?;

    println!(
        "Saved {} bytes, reopened {} chars, rendered {} PNG page(s) (page 0 = {} bytes).",
        archive_bytes.len(),
        reopened.session().snapshot().text.chars().count(),
        png_pages.len(),
        png_pages.first().map_or(0, Vec::len),
    );
    Ok(())
}
