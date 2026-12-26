# pgx2 Feature x Sample Coverage Matrix

Generated deterministically by `scripts/feature_sample_matrix.py` from `fixtures/samples/MANIFEST.sha256.tsv`.

## Corpus Accounting Summary

- **Real documents**: `23` (`21` single-file `.pages`, `1` `.template`, `1` directory bundle with `44` manifest members)
- **Unencrypted validated**: `21/21`
- **Encrypted fail-closed fixtures**: `2`
- **Multi-page real fixtures (>=2 pages)**: `12`
- **Total IWA objects audited across real corpus**: `8108` (`6183` handled = `76.26%`, `1925` unhandled preserved losslessly)

## Per-Document Feature Matrix

| Document | Kind | Container | Mode | Pages | Tables | Drawables | Footnotes | H/F | Comments | IWA Coverage | Valid |
| --- | --- | --- | --- | ---: | ---: | ---: | ---: | :---: | :---: | ---: | :---: |
| `apache_tika/testPages.pages` | `real-doc` | `pages09-xml-zip` | `WordProcessing` | 2 | 1 | 1 | 0 | - | - | 100.0% (103/103) | PASS |
| `apache_tika/testPages2013.pages` | `real-doc` | `iwa13-flat-zip` | `WordProcessing` | 2 | 1 | 1 | 0 | - | - | 63.5% (221/348) | PASS |
| `apache_tika/testPagesComments.pages` | `real-doc` | `pages09-xml-zip` | `WordProcessing` | 2 | 0 | 0 | 0 | - | Y | 100.0% (99/99) | PASS |
| `apache_tika/testPagesHeadersFootersAlphaLower.pages` | `real-doc` | `pages09-xml-zip` | `WordProcessing` | 2 | 0 | 0 | 3 | Y | - | 100.0% (102/102) | PASS |
| `apache_tika/testPagesHeadersFootersAlphaUpper.pages` | `real-doc` | `pages09-xml-zip` | `WordProcessing` | 2 | 0 | 0 | 3 | Y | - | 100.0% (103/103) | PASS |
| `apache_tika/testPagesHeadersFootersFootnotes.pages` | `real-doc` | `pages09-xml-zip` | `WordProcessing` | 2 | 0 | 0 | 3 | Y | - | 100.0% (102/102) | PASS |
| `apache_tika/testPagesHeadersFootersRomanLower.pages` | `real-doc` | `pages09-xml-zip` | `WordProcessing` | 2 | 0 | 0 | 3 | Y | - | 100.0% (102/102) | PASS |
| `apache_tika/testPagesHeadersFootersRomanUpper.pages` | `real-doc` | `pages09-xml-zip` | `WordProcessing` | 2 | 0 | 0 | 3 | Y | - | 100.0% (102/102) | PASS |
| `apache_tika/testPagesLayout.pages` | `real-doc` | `pages09-xml-zip` | `WordProcessing` | 1 | 1 | 5 | 0 | - | - | 100.0% (103/103) | PASS |
| `apache_tika/testPagesPwdProtected.pages` | `real-doc` | `legacy09-encrypted-zip` | `encrypted` | 0 | 0 | 0 | 0 | - | - | N/A | ENC |
| `emoji.pages` | `real-doc` | `iwa13-flat-zip` | `WordProcessing` | 1 | 0 | 0 | 0 | - | - | 74.3% (426/573) | PASS |
| `formatting.pages` | `real-doc` | `iwa13-flat-zip` | `WordProcessing` | 2 | 0 | 0 | 1 | - | - | 74.5% (439/589) | PASS |
| `iwaread_go-magnetar.pages` | `real-doc` | `iwa13-flat-zip` | `WordProcessing` | 9 | 3 | 0 | 0 | - | - | 71.9% (619/861) | PASS |
| `kitchen-sink.pages` | `real-doc` | `iwa13-flat-zip` | `WordProcessing` | 2 | 0 | 0 | 1 | - | - | 74.3% (434/584) | PASS |
| `native_pages/native_custom.template` | `real-template` | `iwa13-flat-zip` | `WordProcessing` | 1 | 0 | 0 | 0 | - | - | 75.8% (426/562) | PASS |
| `native_pages/native_dir_bundle.pages` | `real-dir-bundle` | `iwa13-pkg-dir` | `WordProcessing` | 1 | 1 | 2 | 0 | - | - | 71.9% (471/655) | PASS |
| `native_pages/native_encrypted_pwd.pages` | `real-doc` | `iwpv2-aes128-zip` | `encrypted` | 0 | 0 | 0 | 0 | - | - | N/A | ENC |
| `native_pages/native_korean_typography.pages` | `real-doc` | `iwa13-flat-zip` | `WordProcessing` | 1 | 0 | 0 | 0 | - | - | 74.5% (427/573) | PASS |
| `native_pages/native_page_layout.pages` | `real-doc` | `iwa13-flat-zip` | `PageLayout` | 1 | 0 | 4 | 0 | - | - | 73.4% (434/591) | PASS |
| `native_pages/native_wp_korean_table_image.pages` | `real-doc` | `iwa13-flat-zip` | `WordProcessing` | 1 | 1 | 2 | 0 | - | - | 71.9% (471/655) | PASS |
| `native_pages/native_wp_legacy09.pages` | `real-doc` | `pages09-xml-zip` | `WordProcessing` | 1 | 1 | 2 | 0 | - | - | 100.0% (128/128) | PASS |
| `sample-content.pages` | `real-doc` | `iwa13-flat-zip` | `WordProcessing` | 4 | 0 | 0 | 2 | - | - | 74.3% (449/604) | PASS |
| `swifttext_Sample.pages` | `real-doc` | `iwa13-flat-zip` | `WordProcessing` | 1 | 0 | 0 | 0 | - | - | 74.2% (422/569) | PASS |
