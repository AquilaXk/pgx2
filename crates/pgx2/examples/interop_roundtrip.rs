#![forbid(unsafe_code)]

//! Demonstrates bidirectional OOXML `.docx`, HTML5, and EPUB 3.3 round-trip export/import.

use pgx2::prelude::*;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut editor = PagesBuilder::a4_korean()
        .heading1("Cross-Format Interop Round-Trip")
        .paragraph("Round-tripping structured content through DOCX, HTML5, and EPUB 3.3.")
        .build_editor()?;

    let (docx_bytes, _) = editor.export_docx_bytes(Some("Interop"))?;
    let (html5, _) = editor.export_html5(Some("Interop"))?;
    let (epub_bytes, _) = editor.export_epub3_bytes(Some("Interop"))?;

    let from_docx = Editor::import_docx_bytes(&docx_bytes)?;
    let from_html = Editor::import_html5(&html5)?;
    let from_epub = Editor::import_epub3_bytes(&epub_bytes)?;

    println!(
        "DOCX={}B (chars={}) | HTML5={}B (chars={}) | EPUB3={}B (chars={})",
        docx_bytes.len(),
        from_docx.session().snapshot().text.chars().count(),
        html5.len(),
        from_html.session().snapshot().text.chars().count(),
        epub_bytes.len(),
        from_epub.session().snapshot().text.chars().count(),
    );
    Ok(())
}
