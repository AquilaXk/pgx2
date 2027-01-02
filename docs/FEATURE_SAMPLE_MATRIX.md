# pgx2 Feature x Sample Coverage Matrix

Generated deterministically by `scripts/feature_sample_matrix.py` from `fixtures/samples/MANIFEST.sha256.tsv`.

## Corpus Accounting Summary

- **Real documents**: `42` (`40` single-file `.pages`, `1` `.template`, `1` directory bundle with `44` manifest members)
- **Unencrypted validated**: `40/40`
- **Encrypted fail-closed fixtures**: `2`
- **Multi-page real fixtures (>=2 pages)**: `19`
- **Total IWA objects audited across real corpus**: `20962` (`20962` handled = `100.00%`, `0` unhandled preserved losslessly)

## Per-Document Feature Matrix

| Document | Kind | Container | Mode | Pages | Tables | Drawables | Footnotes | H/F | Comments | IWA Coverage | Valid |
| --- | --- | --- | --- | ---: | ---: | ---: | ---: | :---: | :---: | ---: | :---: |
| `apache_tika/testPages.pages` | `real-doc` | `pages09-xml-zip` | `WordProcessing` | 2 | 1 | 1 | 0 | - | - | 100.0% (127/127) | PASS |
| `apache_tika/testPages2013.pages` | `real-doc` | `iwa13-flat-zip` | `WordProcessing` | 2 | 1 | 1 | 0 | - | - | 100.0% (338/338) | PASS |
| `apache_tika/testPagesComments.pages` | `real-doc` | `pages09-xml-zip` | `WordProcessing` | 2 | 0 | 0 | 0 | - | Y | 100.0% (122/122) | PASS |
| `apache_tika/testPagesHeadersFootersAlphaLower.pages` | `real-doc` | `pages09-xml-zip` | `WordProcessing` | 2 | 0 | 0 | 3 | Y | - | 100.0% (128/128) | PASS |
| `apache_tika/testPagesHeadersFootersAlphaUpper.pages` | `real-doc` | `pages09-xml-zip` | `WordProcessing` | 2 | 0 | 0 | 3 | Y | - | 100.0% (132/132) | PASS |
| `apache_tika/testPagesHeadersFootersFootnotes.pages` | `real-doc` | `pages09-xml-zip` | `WordProcessing` | 2 | 0 | 0 | 3 | Y | - | 100.0% (128/128) | PASS |
| `apache_tika/testPagesHeadersFootersRomanLower.pages` | `real-doc` | `pages09-xml-zip` | `WordProcessing` | 2 | 0 | 0 | 3 | Y | - | 100.0% (128/128) | PASS |
| `apache_tika/testPagesHeadersFootersRomanUpper.pages` | `real-doc` | `pages09-xml-zip` | `WordProcessing` | 2 | 0 | 0 | 3 | Y | - | 100.0% (128/128) | PASS |
| `apache_tika/testPagesLayout.pages` | `real-doc` | `pages09-xml-zip` | `WordProcessing` | 1 | 1 | 5 | 0 | - | - | 100.0% (128/128) | PASS |
| `apache_tika/testPagesPwdProtected.pages` | `real-doc` | `legacy09-encrypted-zip` | `encrypted` | 0 | 0 | 0 | 0 | - | - | N/A | ENC |
| `emoji.pages` | `real-doc` | `iwa13-flat-zip` | `WordProcessing` | 1 | 0 | 0 | 0 | - | - | 100.0% (573/573) | PASS |
| `formatting.pages` | `real-doc` | `iwa13-flat-zip` | `WordProcessing` | 2 | 0 | 0 | 1 | - | - | 100.0% (589/589) | PASS |
| `iwaread_go-magnetar.pages` | `real-doc` | `iwa13-flat-zip` | `WordProcessing` | 9 | 3 | 0 | 0 | - | - | 100.0% (837/837) | PASS |
| `kitchen-sink.pages` | `real-doc` | `iwa13-flat-zip` | `WordProcessing` | 2 | 0 | 0 | 1 | - | - | 100.0% (584/584) | PASS |
| `native_pages/native_academic_paper_showcase.pages` | `real-doc` | `iwa13-flat-zip` | `WordProcessing` | 1 | 1 | 0 | 1 | - | - | 100.0% (710/710) | PASS |
| `native_pages/native_advanced_chart.pages` | `real-doc` | `iwa13-flat-zip` | `WordProcessing` | 1 | 0 | 0 | 0 | - | - | 100.0% (712/712) | PASS |
| `native_pages/native_advanced_dropcap.pages` | `real-doc` | `iwa13-flat-zip` | `WordProcessing` | 1 | 0 | 0 | 0 | - | - | 100.0% (682/682) | PASS |
| `native_pages/native_advanced_equation.pages` | `real-doc` | `iwa13-flat-zip` | `WordProcessing` | 1 | 0 | 0 | 0 | - | - | 100.0% (694/694) | PASS |
| `native_pages/native_advanced_image_mask_rotate.pages` | `real-doc` | `iwa13-flat-zip` | `WordProcessing` | 1 | 0 | 3 | 0 | - | - | 100.0% (701/701) | PASS |
| `native_pages/native_advanced_merged_table.pages` | `real-doc` | `iwa13-flat-zip` | `WordProcessing` | 1 | 1 | 0 | 0 | - | - | 100.0% (653/653) | PASS |
| `native_pages/native_advanced_multicolumn.pages` | `real-doc` | `iwa13-flat-zip` | `WordProcessing` | 2 | 0 | 0 | 0 | - | - | 100.0% (699/699) | PASS |
| `native_pages/native_advanced_toc.pages` | `real-doc` | `iwa13-flat-zip` | `WordProcessing` | 2 | 0 | 0 | 0 | - | - | 100.0% (698/698) | PASS |
| `native_pages/native_chart_suite_multitype.pages` | `real-doc` | `iwa13-flat-zip` | `WordProcessing` | 2 | 0 | 0 | 0 | - | - | 100.0% (648/648) | PASS |
| `native_pages/native_custom.template` | `real-template` | `iwa13-flat-zip` | `WordProcessing` | 1 | 0 | 0 | 0 | - | - | 100.0% (562/562) | PASS |
| `native_pages/native_dir_bundle.pages` | `real-dir-bundle` | `iwa13-pkg-dir` | `WordProcessing` | 1 | 1 | 2 | 0 | - | - | 100.0% (647/647) | PASS |
| `native_pages/native_dtp_brochure_pagelayout.pages` | `real-doc` | `iwa13-flat-zip` | `PageLayout` | 2 | 0 | 15 | 0 | - | - | 100.0% (673/673) | PASS |
| `native_pages/native_encrypted_pwd.pages` | `real-doc` | `iwpv2-aes128-zip` | `encrypted` | 0 | 0 | 0 | 0 | - | - | N/A | ENC |
| `native_pages/native_grouped_shapes_arrows_shadows.pages` | `real-doc` | `iwa13-flat-zip` | `WordProcessing` | 1 | 0 | 2 | 0 | - | - | 100.0% (685/685) | PASS |
| `native_pages/native_invoice_live_formulas_table.pages` | `real-doc` | `iwa13-flat-zip` | `WordProcessing` | 1 | 1 | 0 | 0 | - | - | 100.0% (653/653) | PASS |
| `native_pages/native_korean_typography.pages` | `real-doc` | `iwa13-flat-zip` | `WordProcessing` | 1 | 0 | 0 | 0 | - | - | 100.0% (573/573) | PASS |
| `native_pages/native_mixed_portrait_landscape_sections.pages` | `real-doc` | `iwa13-flat-zip` | `WordProcessing` | 3 | 1 | 0 | 0 | - | - | 100.0% (772/772) | PASS |
| `native_pages/native_modern_comments_tracked_changes.pages` | `real-doc` | `iwa13-flat-zip` | `WordProcessing` | 1 | 0 | 0 | 0 | - | Y | 100.0% (592/592) | PASS |
| `native_pages/native_modern_footnotes_endnotes.pages` | `real-doc` | `iwa13-flat-zip` | `WordProcessing` | 2 | 0 | 0 | 5 | - | - | 100.0% (589/589) | PASS |
| `native_pages/native_modern_headers_footers_pagenum.pages` | `real-doc` | `iwa13-flat-zip` | `WordProcessing` | 3 | 0 | 0 | 0 | Y | - | 100.0% (587/587) | PASS |
| `native_pages/native_multilingual_cjk_rtl_bidi.pages` | `real-doc` | `iwa13-flat-zip` | `WordProcessing` | 1 | 0 | 0 | 0 | - | - | 100.0% (575/575) | PASS |
| `native_pages/native_nested_lists_links_callouts.pages` | `real-doc` | `iwa13-flat-zip` | `WordProcessing` | 1 | 0 | 0 | 0 | - | - | 100.0% (586/586) | PASS |
| `native_pages/native_page_layout.pages` | `real-doc` | `iwa13-flat-zip` | `PageLayout` | 1 | 0 | 4 | 0 | - | - | 100.0% (591/591) | PASS |
| `native_pages/native_resume_cv_layout.pages` | `real-doc` | `iwa13-flat-zip` | `WordProcessing` | 1 | 2 | 0 | 0 | - | - | 100.0% (760/760) | PASS |
| `native_pages/native_wp_korean_table_image.pages` | `real-doc` | `iwa13-flat-zip` | `WordProcessing` | 1 | 1 | 2 | 0 | - | - | 100.0% (647/647) | PASS |
| `native_pages/native_wp_legacy09.pages` | `real-doc` | `pages09-xml-zip` | `WordProcessing` | 1 | 1 | 2 | 0 | - | - | 100.0% (158/158) | PASS |
| `sample-content.pages` | `real-doc` | `iwa13-flat-zip` | `WordProcessing` | 6 | 0 | 0 | 2 | - | - | 100.0% (604/604) | PASS |
| `swifttext_Sample.pages` | `real-doc` | `iwa13-flat-zip` | `WordProcessing` | 1 | 0 | 0 | 0 | - | - | 100.0% (569/569) | PASS |
