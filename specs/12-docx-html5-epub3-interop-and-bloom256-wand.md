# Specification 12: DOCX/HTML5/EPUB 3 Bidirectional Interop & 3rd-Gen Bloom256 + Block-Max WAND Multi-Doc Query Engine (Wave 8, v0.12.0)

## 1. Scope & Engineering Provenance

This specification defines the Wave 8 (`v0.12.0`, ABI `0x000C_0000`) bidirectional document interoperability layer (`pgx2-interop`) and the 3rd-generation multi-document full-text & structural query engine (`pgx2-query::bloom_wand`). All designs are derived exclusively from public standards and academic literature:

- **ECMA-376 5th Edition (ISO/IEC 29500-1)**: Open Packaging Conventions (OPC), WordprocessingML (`word/document.xml`, `word/styles.xml`, `word/numbering.xml`, `word/footnotes.xml`, `word/_rels/document.xml.rels`), and Office Math Markup Language (OMML, `m:oMathPara`, `m:oMath`).
- **WHATWG HTML5, W3C CSS Paged Media (`@page`), and W3C MathML 3.0**: Self-contained semantic HTML5 export and import with inline SVG vector charts (`TSCharts`), inline `<math>` MathML 3 equations (`EquationKit`), and Base64 data-URI media.
- **W3C EPUB 3.3 (Open Container Format, Package Document 3.3, Navigation Document 3.3)**: Uncompressed `mimetype` (`application/epub+zip`) at ZIP byte offset 30..58, `META-INF/container.xml`, `OEBPS/content.opf`, `OEBPS/nav.xhtml` (`epub:type="toc"`), and chapter-partitioned XHTML5 spine documents.
- **Broder & Mitzenmacher (2004) / Kirsch & Mitzenmacher (2006)**: Double-hashed 256-bit `[u64; 4]` Bloom filter (`Bloom256`) for O(1) 4-word bitwise `AND` pruning.
- **Ding & Suel (2011), "Faster Top-k Document Retrieval Using Block-Max Indexes"**: 64-document posting blocks with precomputed block upper-bound BM25 scores (`Block-Max WAND`) that dynamically prune blocks and pivot documents whose upper bound cannot beat the current top-K heap threshold `theta`.

## 2. Security Budgets (`PGX2-B024..B026`)

- `PGX2-B024` (`InteropXmlDepthExceeded`): Maximum XML/XHTML element nesting depth (`strict_default = 128`) enforced in the streaming pull parser (`XmlArena::parse_str`) before any heap tree expansion.
- `PGX2-B025` (`InteropArchiveEntriesExceeded`): Maximum OPC/OCF ZIP member count (`strict_default = 4096`) enforced before inflating `.docx` or `.epub` containers.
- `PGX2-B026` (`CorpusQueryPostingListExceeded`): Maximum cumulative inverted-index posting tuples (`strict_default = 4_000_000`) across a `MultiDocCorpusIndex`.

## 3. Zero-3P Streaming XML 1.0 Arena & Deterministic Serializer

`pgx2_interop::xml_pull` implements:
1. Pull tokenizer supporting XML declarations (`<?xml ...?>`), DOCTYPE/comments skipping, CDATA sections (`<![CDATA[...]]>`), character entities (`&amp;`, `&lt;`, `&gt;`, `&quot;`, `&apos;`, decimal `&#NNN;`, hex `&#xHHH;`), and namespace-prefixed QNames (`prefix:local`).
2. `XmlArena`: Flat `Vec<XmlNode>` arena (`XmlNodeId(u32)`) eliminating recursive `Box`/`Rc` trees while guaranteeing `depth <= budget.max_interop_xml_depth` (`PGX2-B024`).
3. `XmlWriter`: Deterministic attribute-ordered serializer producing canonical UTF-8 XML/XHTML payloads.

## 4. Bidirectional ECMA-376 DOCX, Semantic HTML5, and W3C EPUB 3.3

1. **DOCX (`pgx2_interop::docx`)**:
   - Export (`export_pages_to_docx`): Emits `[Content_Types].xml`, `_rels/.rels`, `word/document.xml`, `word/_rels/document.xml.rels`, `word/styles.xml`, `word/numbering.xml`, `word/footnotes.xml`, and `word/media/*` compressed with Deflate Method 8 (`pgx2_image::deflate_compress`) and IEEE CRC-32 (`pgx2_container::crc32_ieee_fast`). Translates `PagesDocument` headings (`Heading1..Heading6`), styled UTF-16 runs, ordered/bullet lists, hyperlinks, footnotes, TST tables (including merged spans, cell alignments, borders, and evaluated formula values), and `EquationKit` LaTeX ASTs into native OMML (`m:f`, `m:rad`, `m:sSup`, `m:sSub`, `m:sSubSup`, `m:nary`, `m:m`, `m:d`, `m:r`).
   - Import (`import_docx_to_pages`): Parses OPC relationships, styles, footnotes, `<w:p>` paragraphs, `<w:r>` styled runs, `<w:hyperlink>`, `<w:tbl>` tables (`w:gridSpan`, `w:vMerge`), and `<m:oMath>` OMML equations back into a pure-Rust `PagesDocument`.
2. **HTML5 (`pgx2_interop::html5`)**:
   - Export (`export_pages_to_html5`): Produces self-contained `<!DOCTYPE html>` with `@page` print CSS, `<nav role="doc-toc">`, semantic headings/lists/tables, inline SVG `TSCharts`, inline `<math>` MathML 3 (`data-latex`), Base64 data-URI images, and `<aside role="doc-endnotes">`.
   - Import (`import_html5_to_pages`): Reconstructs headings, character styling, hyperlinks, lists, tables, and `<math>` equations into `PagesDocument`.
3. **EPUB 3.3 (`pgx2_interop::epub3`)**:
   - Export (`export_pages_to_epub3`): Writes `mimetype` as entry #0 with ZIP Method 0 (uncompressed, 0 extra bytes, exact offset `38..58 == b"application/epub+zip"`), `META-INF/container.xml`, `OEBPS/content.opf`, `OEBPS/nav.xhtml`, `OEBPS/styles.css`, and chapter-split `OEBPS/chapter_NNN.xhtml` files with `properties="mathml svg"` where applicable.
   - Validation (`Epub3Inspector`) & Import (`import_epub3_to_pages`): Verifies OCF `mimetype` framing, `container.xml` rootfile pointer, OPF manifest/spine integrity, navigation TOC links, and roundtrips spine XHTML chapters back into `PagesDocument`.

## 5. 3rd-Gen `Bloom256 + Block-Max WAND` Multi-Document Query Engine

`pgx2_query::bloom_wand` indexes multi-document `.pages` corpora across body paragraphs, headings, tables, equations, and footnotes:
- **Tokenization**: Case-folded Unicode alphanumeric words plus Hangul/CJK character bigrams so Korean compound words match without external morphological dictionaries.
- **`Bloom256` (`[u64; 4]`)**: 4 double-hashed bit indices `(h1 + k * h2) & 255` (`k = 0..4`). Conjunctive query prefiltering tests `(doc_sig.words[w] & query_sig.words[w]) == query_sig.words[w]` across 4 registers in O(1).
- **`Block-Max WAND` (`64`-doc blocks)**: Each posting list is partitioned into blocks of up to 64 sorted `doc_id`s with `max_doc_id` and `block_max_score` (`IDF * max_tf_norm`, Okapi BM25 `k1 = 1.2`, `b = 0.75`). During top-K evaluation, cursors are sorted by `doc_id`; once cumulative `upper_bound` exceeds heap floor `theta`, shallow block-max checks skip entire 64-doc blocks whose `block_max` sum cannot exceed `theta`, yielding exact top-K score parity with `naive_full_scan_bm25_topk` while skipping non-competitive blocks and documents.
