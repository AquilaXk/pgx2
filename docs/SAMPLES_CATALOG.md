# pgx2 Sample Corpus Catalog

This catalog indexes all **42 real documents** (`39` visual parity-eligible `.pages` fixtures, `2` encrypted fail-closed fixtures, `1` `.template` archive, including `1` unpacked directory bundle with `44` manifest members) and **10 synthetic conformance fixtures** verified by SHA-256 in [`fixtures/samples/MANIFEST.sha256.tsv`](../fixtures/samples/MANIFEST.sha256.tsv).

All digests are audited on every build by `pgx2-cli verify-hygiene .`, and per-document IWA object coverage (`20,761 / 20,769` objects handled = `99.96%`, `8` unknown objects preserved losslessly) is tracked deterministically in [`docs/FEATURE_SAMPLE_MATRIX.md`](FEATURE_SAMPLE_MATRIX.md) and [`docs/feature-sample-matrix.json`](feature-sample-matrix.json).

## Corpus Breadth Comparison

Compared against widely used open-source `.pages` parser test suites, `pgx2` exercises both legacy XML archives and modern v14.5 IWA features across single-file ZIPs, unpacked package directories, templates, and `.iwpv2` encrypted containers:

| Open-Source Reference Suite | Real `.pages` / `.template` Docs | Format & Feature Coverage |
| --- | ---: | --- |
| `apache/tika` (`tika-parser-apple-module`) | 10 | 9 legacy `'09` XML (prose, comments, layout, encrypted, 5 header/footer variants) + 1 modern v5 IWA |
| `LibreOffice/libetonyek` (`src/test/data`) | 6 | Smoke fixtures: 2 legacy `'09` + 4 v5 ZIP/package containers |
| `LennartHennigs/pages2md` (`tests/samples`) | 4 | Modern IWA prose (`sample-content`, `formatting`, `kitchen-sink`, `emoji`) |
| `Cocoanetics/SwiftText` (`Tests/.../Resources`) | 1 | Single modern IWA prose document (`Sample.pages`) |
| `wmentor/iwaread` (`testdata`) | 1 | Single modern IWA technical document (`go-magnetar.pages`: Cyrillic, code, tables, images) |
| **`pgx2` (`fixtures/samples/`)** | **42 real (+10 synthetic = 52)** | **16 permissive upstream black-box samples + 26 clean-room v14.5 fixtures** covering charts, equations, PageLayout/DTP, live-formula & merged tables, grouped vector shapes, drop caps, TOC, multicolumn, CJK/RTL BiDi, comments/tracked changes, headers/footers/footnotes, legacy `'09`, `.iwpv2` encryption, `.template`, and directory bundles |

## CLI Inspection & Rendering Commands

```bash
# Verify SHA-256 digests across all 95 manifest entries
./target/release/pgx2-cli verify-hygiene .

# Inspect container format, IWA object coverage, layout, and drawables
./target/release/pgx2-cli inspect fixtures/samples/native_pages/native_chart_suite_multitype.pages
./target/release/pgx2-cli validate fixtures/samples/native_pages/native_chart_suite_multitype.pages --strict --json
./target/release/pgx2-cli inspect-layout fixtures/samples/native_pages/native_dtp_brochure_pagelayout.pages
./target/release/pgx2-cli inspect-drawables fixtures/samples/native_pages/native_grouped_shapes_arrows_shadows.pages

# Render PNG pages and export deterministic PDF 1.7
./target/release/pgx2-cli render-png fixtures/samples/native_pages/native_academic_paper_showcase.pages /tmp/out_png --dpi 96 --parallel
./target/release/pgx2-cli export-pdf fixtures/samples/native_pages/native_academic_paper_showcase.pages /tmp/out.pdf --inspect
```

## 1. Modern v14.5 Showcase & Advanced Features (12 Fixtures)

| Fixture (`fixtures/samples/...`) | Container | Mode | Pages | Covered Features & IWA Primitives |
| --- | --- | --- | ---: | --- |
| `native_pages/native_advanced_dropcap.pages` | `iwa13-flat-zip` | `WordProcessing` | 1 | Three-line drop-cap paragraphs wrapping English and Korean prose (`TSWP` drop-cap styling) |
| `native_pages/native_advanced_image_mask_rotate.pages` | `iwa13-flat-zip` | `WordProcessing` | 1 | Rotated elliptically masked image (`TSD` mask + rotation), gradient & drop-shadow shapes, tight text wrap |
| `native_pages/native_advanced_multicolumn.pages` | `iwa13-flat-zip` | `WordProcessing` | 2 | Multi-column (2-col and 3-col) sections with column rules and balanced English/Korean text flow |
| `native_pages/native_advanced_toc.pages` | `iwa13-flat-zip` | `WordProcessing` | 2 | Multi-level H1/H2/H3 Table of Contents with page numbers followed by structured chapters |
| `native_pages/native_grouped_shapes_arrows_shadows.pages` | `iwa13-flat-zip` | `WordProcessing` | 1 | Nested `TSD.GroupArchive` (`3008`) flowchart & overlay diagrams, directional arrows, polygon/diamond/hexagon/star/callout presets, drop shadows, alpha overlays |
| `native_pages/native_mixed_portrait_landscape_sections.pages` | `iwa13-flat-zip` | `WordProcessing` | 3 | Three independent `TP.SectionArchive` (`10011`) sections (Portrait -> Landscape-authored wide telemetry -> Portrait) with distinct headers, margins, and 5-column data table |
| `native_pages/native_nested_lists_links_callouts.pages` | `iwa13-flat-zip` | `WordProcessing` | 1 | 4-level nested bullets, tiered decimal (`1.1.1.1.`), Upper Roman & Lower Alpha lists (`2023`), external hyperlinks (`2032`), bordered/shaded callout paragraphs |
| `native_pages/native_resume_cv_layout.pages` | `iwa13-flat-zip` | `WordProcessing` | 1 | Real-world 1-page resume/CV with circular masked procedural avatar, borderless layout tables, right-aligned dot-leader tab stops, small-caps & tracking |
| `emoji.pages` | `iwa13-flat-zip` | `WordProcessing` | 1 | Modern IWA emoji & color glyph stress fixture (`LennartHennigs/pages2md`, MIT) |
| `formatting.pages` | `iwa13-flat-zip` | `WordProcessing` | 2 | Character/paragraph formatting, inline styles, and footnote (`LennartHennigs/pages2md`, MIT) |
| `kitchen-sink.pages` | `iwa13-flat-zip` | `WordProcessing` | 2 | Mixed headings, lists, rich runs, and footnote (`LennartHennigs/pages2md`, MIT) |
| `sample-content.pages` | `iwa13-flat-zip` | `WordProcessing` | 4 | Multi-page structured prose and footnotes (`LennartHennigs/pages2md`, MIT) |

## 2. PageLayout / DTP Mode (2 Fixtures)

| Fixture (`fixtures/samples/...`) | Container | Mode | Pages | Covered Features & IWA Primitives |
| --- | --- | --- | ---: | --- |
| `native_pages/native_dtp_brochure_pagelayout.pages` | `iwa13-flat-zip` | `PageLayout` | 2 | 2-page DTP brochure/newsletter with 15 top-level drawables: banner shape, procedural gradient badge image, rotated promo badge, floating text boxes, semi-transparent callout cards, and divider rules |
| `native_pages/native_page_layout.pages` | `iwa13-flat-zip` | `PageLayout` | 1 | Freeform PageLayout canvas with floating text boxes and geometric shapes |

## 3. Charts & Live-Formula Tables (5 Fixtures)

| Fixture (`fixtures/samples/...`) | Container | Mode | Pages | Covered Features & IWA Primitives |
| --- | --- | --- | ---: | --- |
| `native_pages/native_chart_suite_multitype.pages` | `iwa13-flat-zip` | `WordProcessing` | 2 | 4 native `TSCH` charts: stacked column, multi-series line with markers, stacked area, and donut charts with titles, legends, and major gridlines |
| `native_pages/native_advanced_chart.pages` | `iwa13-flat-zip` | `WordProcessing` | 1 | Clustered column and pie charts with explicit series colors, axis labels, and legends |
| `native_pages/native_invoice_live_formulas_table.pages` | `iwa13-flat-zip` | `WordProcessing` | 1 | Commercial services invoice table with live `SUM`, `AVERAGE`, and conditional `IF` formulas (`CalculationEngine`), currency & percent number formats, header/footer rows, and alternating shading |
| `native_pages/native_advanced_merged_table.pages` | `iwa13-flat-zip` | `WordProcessing` | 1 | Merged table (`colspan` + `rowspan`), header row/column, footer row, custom cell fills, and live `SUM` totals |
| `apache_tika/testPages2013.pages` | `iwa13-flat-zip` | `WordProcessing` | 2 | Early modern IWA document with inline table and embedded graphic (`apache/tika`, Apache-2.0) |

## 4. Equations & Technical Documents (4 Fixtures)

| Fixture (`fixtures/samples/...`) | Container | Mode | Pages | Covered Features & IWA Primitives |
| --- | --- | --- | ---: | --- |
| `native_pages/native_academic_paper_showcase.pages` | `iwa13-flat-zip` | `WordProcessing` | 1 | Two-column technical preprint combining full-width title/abstract, display equation (`3005`), procedural figure with caption, benchmark table, footnote, and bibliography |
| `native_pages/native_advanced_equation.pages` | `iwa13-flat-zip` | `WordProcessing` | 1 | Inline and display EquationKit (`3005`) formulas covering fractions, integrals, matrices, radicals, Greek symbols, and piecewise cases |
| `iwaread_go-magnetar.pages` | `iwa13-flat-zip` | `WordProcessing` | 9 | 9-page technical specification with Cyrillic text, code blocks, 3 tables, and figures (`wmentor/iwaread`, MIT) |
| `swifttext_Sample.pages` | `iwa13-flat-zip` | `WordProcessing` | 1 | Compact modern IWA technical prose fixture (`Cocoanetics/SwiftText`, MIT) |

## 5. Multilingual, CJK & RTL BiDi Typography (3 Fixtures)

| Fixture (`fixtures/samples/...`) | Container | Mode | Pages | Covered Features & IWA Primitives |
| --- | --- | --- | ---: | --- |
| `native_pages/native_multilingual_cjk_rtl_bidi.pages` | `iwa13-flat-zip` | `WordProcessing` | 1 | Mixed Korean (Hangul), Japanese (Kanji/Kana), Simplified Chinese, Arabic RTL BiDi, Hebrew RTL BiDi, emoji, and Latin numerals in one document |
| `native_pages/native_korean_typography.pages` | `iwa13-flat-zip` | `WordProcessing` | 1 | Clean-room Korean, Japanese, Chinese, and Latin typography calibration fixture |
| `native_pages/native_wp_korean_table_image.pages` | `iwa13-flat-zip` | `WordProcessing` | 1 | Korean word-processing document with embedded table and `Data/` PNG badge |

## 6. Headers, Footers, Comments, Footnotes & Revisions (3 Modern IWA Fixtures)

| Fixture (`fixtures/samples/...`) | Container | Mode | Pages | Covered Features & IWA Primitives |
| --- | --- | --- | ---: | --- |
| `native_pages/native_modern_headers_footers_pagenum.pages` | `iwa13-flat-zip` | `WordProcessing` | 3 | Different first-page header/footer, mirrored even/odd running headers with separator rules, and dynamic `{page} of {pages}` smartfields (`2043`) |
| `native_pages/native_modern_comments_tracked_changes.pages` | `iwa13-flat-zip` | `WordProcessing` | 1 | Multi-author collaborative review comments (`2062` highlights / `3056` comment storage) and tracked changes (insertions and deletions) |
| `native_pages/native_modern_footnotes_endnotes.pages` | `iwa13-flat-zip` | `WordProcessing` | 2 | Multi-page scholarly apparatus with 5 wrapped footnotes/endnotes (`f16`, `2004`/`2008`) and external hyperlinks (`2032`) |

## 7. Legacy '09 XML Archives (9 Fixtures)

| Fixture (`fixtures/samples/...`) | Container | Mode | Pages | Covered Features |
| --- | --- | --- | ---: | --- |
| `native_pages/native_wp_legacy09.pages` | `pages09-xml-zip` | `WordProcessing` | 1 | Clean-room Legacy `'09` XML export saved by the reference app with table and drawables |
| `apache_tika/testPages.pages` | `pages09-xml-zip` | `WordProcessing` | 2 | Classic `'09` XML multi-page prose, table, and graphic (`apache/tika`, Apache-2.0) |
| `apache_tika/testPagesComments.pages` | `pages09-xml-zip` | `WordProcessing` | 2 | Legacy `'09` comments and annotations |
| `apache_tika/testPagesHeadersFootersAlphaLower.pages` | `pages09-xml-zip` | `WordProcessing` | 2 | Headers, footers, footnotes, and lowercase alphabetic page numbering |
| `apache_tika/testPagesHeadersFootersAlphaUpper.pages` | `pages09-xml-zip` | `WordProcessing` | 2 | Headers, footers, footnotes, and uppercase alphabetic page numbering |
| `apache_tika/testPagesHeadersFootersFootnotes.pages` | `pages09-xml-zip` | `WordProcessing` | 2 | Headers, footers, and multi-page footnotes |
| `apache_tika/testPagesHeadersFootersRomanLower.pages` | `pages09-xml-zip` | `WordProcessing` | 2 | Headers, footers, footnotes, and lowercase Roman numbering |
| `apache_tika/testPagesHeadersFootersRomanUpper.pages` | `pages09-xml-zip` | `WordProcessing` | 2 | Headers, footers, footnotes, and uppercase Roman numbering |
| `apache_tika/testPagesLayout.pages` | `pages09-xml-zip` | `WordProcessing` | 1 | Legacy `'09` floating drawables and table layout |

## 8. Encrypted `.iwpv2`, Templates & Directory Bundles (4 Fixtures)

| Fixture (`fixtures/samples/...`) | Kind | Container | Mode | Pages | Covered Features |
| --- | --- | --- | --- | ---: | --- |
| `native_pages/native_encrypted_pwd.pages` | `real-doc` | `iwpv2-aes128-zip` | `encrypted` | 0 | Modern `.iwpv2` password-protected fixture (AES-128-CBC + PBKDF2-HMAC-SHA1; password `pgx2-fixture-pass`), fail-closed without password |
| `apache_tika/testPagesPwdProtected.pages` | `real-doc` | `legacy09-encrypted-zip` | `encrypted` | 0 | Legacy `'09` encrypted package (`apache/tika`, Apache-2.0), fail-closed |
| `native_pages/native_custom.template` | `real-template` | `iwa13-flat-zip` | `WordProcessing` | 1 | Native `.template` document template archive |
| `native_pages/native_dir_bundle.pages/` | `real-dir-bundle` | `iwa13-pkg-dir` | `WordProcessing` | 1 | Unpacked directory-bundle `.pages` package (`44` SHA-256 verified member files) |

## 9. Synthetic Conformance Fixtures (10 Fixtures)

Generated deterministically in `fixtures/samples/synthetic/` (`synthetic-doc` in `MANIFEST.sha256.tsv`) for fast unit/conformance testing without depending on desktop preview oracles:

- `synth_01_full_sample.pages` — Full-feature synthetic smoke document
- `synth_02_multipage_report.pages` — Multi-page pagination and section breaks
- `synth_03_financial_table_formulas.pages` — Formula engine (`SUM`, `AVERAGE`, `IF`) and BID128 numeric cells
- `synth_04_charts_dual_axis.pages` — Dual-axis and multi-series vector charts
- `synth_05_equations_mathml.pages` — EquationKit / MathML formula trees
- `synth_06_cjk_korean_typography.pages` — Hangul and CJK line-breaking / kinsoku rules
- `synth_07_rtl_bidi_scripts.pages` — Arabic and Hebrew BiDi reordering
- `synth_08_floating_drawables.pages` — Floating shapes, z-order, and text wrap obstacles
- `synth_09_page_layout_spreads.pages` — PageLayout mode multi-spread positioning
- `synth_10_rich_styles_emoji.pages` — Rich character runs and color emoji rendering

## Provenance & Integrity

- Every third-party black-box fixture is unmodified and carries its upstream MIT or Apache-2.0 attribution in [`fixtures/samples/THIRD_PARTY_NOTICES.md`](../fixtures/samples/THIRD_PARTY_NOTICES.md).
- Every `native_pages/` fixture is original clean-room content saved by the local desktop reference app (`v14.5`) with authentic `Metadata/BuildVersionHistory.plist`, `Metadata/Properties.plist`, and embedded `preview.jpg` oracles (zero copyrighted text/images and zero circular previews).
