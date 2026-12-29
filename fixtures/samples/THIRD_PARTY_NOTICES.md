# Third-Party Black-Box Sample Documents (`fixtures/samples/`)

All third-party `.pages` binary documents in `fixtures/samples/` are unmodified black-box conformance test inputs distributed under permissive **MIT** or **Apache-2.0** licenses by their respective upstream authors. Zero source code or `.proto` definitions from these repositories were copied into `pgx2`. All digests are verified by `pgx2-cli verify-hygiene` against `fixtures/samples/MANIFEST.sha256.tsv`.

## 1. `Cocoanetics/SwiftText` (MIT License)

- Upstream URL: `https://github.com/Cocoanetics/SwiftText`
- License: MIT (`Copyright (c) Oliver Drobnik / Cocoanetics`)
- Fixture:
  - `fixtures/samples/swifttext_Sample.pages` (`97,957` bytes, SHA-256 `7a9d20cd2a07c9eea9748a7c2ff9f0b24b7487e66740bf85528161388c32ffcd`) — from `Tests/SwiftTextPagesTests/Resources/Sample.pages`.

## 2. `LennartHennigs/pages2md` (MIT License)

- Upstream URL: `https://github.com/LennartHennigs/pages2md`
- License: MIT (`Copyright (c) Lennart Hennigs`)
- Fixtures:
  - `fixtures/samples/emoji.pages` (`99,073` bytes, SHA-256 `cce584e4c6c32b0954da91859238155f8e4dd25182e3e02a3283e538b76bd104`) — from `tests/samples/emoji.pages`.
  - `fixtures/samples/formatting.pages` (`201,411` bytes, SHA-256 `0e69e7dcdedd01f644114a4cabc9a6dcf2aaf31aa3a5af9d5704b281643b3feb`) — from `tests/samples/formatting.pages`.
  - `fixtures/samples/kitchen-sink.pages` (`242,514` bytes, SHA-256 `7ed03ef65e061cc50b020562fbe73857b5024b55c6f84ebf454f477b8a703f9c`) — from `tests/samples/kitchen-sink.pages`.
  - `fixtures/samples/sample-content.pages` (`96,624` bytes, SHA-256 `34b4ad8d1fc71ee3ac24bfb6be0aa0e78f4a708bc0e99b7bc3bdf3539a785ca4`) — from `tests/samples/sample-content.pages`.

## 3. `wmentor/iwaread` (MIT License)

- Upstream URL: `https://github.com/wmentor/iwaread`
- License: MIT (`Copyright (c) wmentor`)
- Fixture:
  - `fixtures/samples/iwaread_go-magnetar.pages` (`285,633` bytes, SHA-256 `1b7b91c46f4f97c2984c0017c5e977776f805d2086333a0f39c067f1c4a990dd`) — from `testdata/go-magnetar.pages`.

## 4. Apache Tika (`apache/tika`, Apache-2.0 License)

- Upstream URL: `https://github.com/apache/tika` (commit `67c71c1e8724`)
- License: Apache License, Version 2.0 (`Copyright The Apache Software Foundation`)
- Fixtures (in `fixtures/samples/apache_tika/`):
  - `testPages.pages` (`134,152` bytes, SHA-256 `a276a2784a9ce6ea4aba7fe2cbfd555fe2edecf4db7dbe1f0998c803a150f446`) — Pages '09 XML format.
  - `testPages2013.pages` (`237,567` bytes, SHA-256 `1819dd1f4a04fd22018afcaa3743802f891e092c0974a4193498fb4a1173f2ee`) — Pages 2013 IWA format.
  - `testPagesComments.pages` (`154,546` bytes, SHA-256 `b6faecca227e13fc705a35332dda005242ae1b1a1dde4939470730fb4dc68efa`) — Pages '09 comments.
  - `testPagesHeadersFootersAlphaLower.pages` (`168,501` bytes, SHA-256 `dd6782cd124201783f0e4103a0860ca6202f07fd86b939f02e3694600f12cbdd`) — lowercase alpha numbering.
  - `testPagesHeadersFootersAlphaUpper.pages` (`168,995` bytes, SHA-256 `f1652c7d3c38e737e74066d9403c3a64660e71dfe37ce494bcd1351b92619059`) — uppercase alpha numbering.
  - `testPagesHeadersFootersFootnotes.pages` (`177,328` bytes, SHA-256 `99d50cc7c6eaa14bb3c3b87c8163134673268da22846b1832674f40a54041dc8`) — headers, footers, and footnotes.
  - `testPagesHeadersFootersRomanLower.pages` (`103,923` bytes, SHA-256 `b631ff2c6bd44bd227ce077113d800ea578927fb52de1b3c265d9b36e4fde917`) — lowercase Roman numbering.
  - `testPagesHeadersFootersRomanUpper.pages` (`174,197` bytes, SHA-256 `703a25faf3e75076aad4116abceab45c4f50af426077cbc823644fbe66aca424`) — uppercase Roman numbering.
  - `testPagesLayout.pages` (`66,480` bytes, SHA-256 `6157fe7a95f7bc7d42251872f990d2f2d589f7f5e25a52b58e25c14cc447a4b2`) — Page Layout mode.
  - `testPagesPwdProtected.pages` (`33,166` bytes, SHA-256 `19f6aa69facc4d20abe7ee21fcf1d7cf695b41135dc0d803aa2621f94b30ee81`) — legacy Pages '09 encrypted package.

## 5. Original QA-Authored Apple Pages 14.5 Fixtures (MIT License)

- Author: `pgx2` contributors (created natively with Apple Pages 14.5 on macOS)
- License: MIT
- Fixtures (in `fixtures/samples/native_pages/`):
  - `native_wp_korean_table_image.pages` (`161,943` bytes, SHA-256 `20bdfd7d219520dcf3b3abfd50ae5d59cd7958794e7bf43d661ea98e36fcee69`) — Word Processing mode with Korean/CJK text, embedded table, and `Data/` PNG graphic.
  - `native_wp_legacy09.pages` (`310,944` bytes, SHA-256 `be5e4cc752498fca3ce258f50724098448222f0a8cdfe640eeb19a481fd87844`) — Apple Pages '09 XML export from Pages 14.5.
  - `native_page_layout.pages` (`112,088` bytes, SHA-256 `39f31c88ab3c0e956394056d0bd1b380d5a971706f77c84c9d16e18f320487b4`) — Page Layout mode with floating text boxes and shapes.
  - `native_korean_typography.pages` (`124,696` bytes, SHA-256 `31f13fbef15a4e10be7e6da2c6aba65a78426fa14a6376a1818184d4735a8174`) — Multilingual Korean/Japanese/Chinese/Latin typography fixture.
  - `native_encrypted_pwd.pages` (`73,788` bytes, SHA-256 `458dffabf259b43bb8182e5c65e06c1c3d264f11193ce97a801a90cc0a32df90`) — Modern `.iwpv2` password-protected fixture (AES-128-CBC + PBKDF2-HMAC-SHA1, password: `pgx2-fixture-pass`).
  - `native_custom.template` (`99,434` bytes, SHA-256 `3741910c984001212e1696a2cdc6564bf8af342f83e36c9d62c9600b75b9ad65`) — Apple Pages `.template` bundle.
  - `native_dir_bundle.pages/` (`Index/Document.iwa`: `8,551` bytes, SHA-256 `d1534e6bcf591623e99dc40b9c58424a5eea1efdf2080a4220bd2e8a385b23b1`) — Unpacked directory-bundle `.pages` package.
  - `native_advanced_chart.pages` (`686,151` bytes, SHA-256 `dbcc283981b7bc27063c8fb7760198a897772163fc28909be5aa879abe05273d`) — Clustered column + pie charts with titles, axis labels, series colors, and legends.
  - `native_advanced_dropcap.pages` (`736,433` bytes, SHA-256 `a1ee4af41007cdb76dce6ba9cc4087959258432c26b0edd0b814542dd8d46d86`) — Three-line drop-cap paragraphs wrapping English and Korean body text.
  - `native_advanced_equation.pages` (`1,057,539` bytes, SHA-256 `c74c63e7d96634a09c748ace8c03d5d2ddec71a2d81db6267cdb0ea4068202eb`) — Inline and display equations (fractions, integrals, matrices, radicals, Greek symbols, piecewise cases).
  - `native_advanced_image_mask_rotate.pages` (`783,169` bytes, SHA-256 `6ea881e7aacaad48c43fb522e214e7e903b81dbd05e03a4d1fc63009310b77be`) — Rotated elliptically masked/cropped procedural image, linear/radial gradient & drop-shadowed vector shapes, and square/tight text wrapping.
  - `native_advanced_merged_table.pages` (`149,846` bytes, SHA-256 `9b010b1f6916b6665ae05fab15d16a04daf9772d96af184c24484d1240d96721`) — Merged table (`colspan` + `rowspan`, header row/col + footer row, alternating & custom cell fills, live `SUM` formula totals).
  - `native_advanced_multicolumn.pages` (`766,039` bytes, SHA-256 `45e85e259aa88e28d5b8b70c205d79c42556a1a87b9bd69c3eecfbd5dc7209f8`) — Multi-column (2-col & 3-col) layout with column rules, section break, and balanced English/Korean body flow.
  - `native_advanced_toc.pages` (`723,337` bytes, SHA-256 `22f86ede138a19f4556e3245c67ca070804362b5ba57c342fee0241d1b1f5b70`) — Multi-level H1/H2/H3 Table of Contents with page numbers followed by structured sections.
  - `native_academic_paper_showcase.pages` (`430,491` bytes, SHA-256 `8cf76401e1a096858a11798af1927fa461ca5bca198d63e1c19b07ac6af5482f`) — Clean-room two-column technical paper with full-width title/abstract, display equation (`3005`), procedural figure with caption, benchmark table, footnote, and bibliography.
  - `native_chart_suite_multitype.pages` (`164,021` bytes, SHA-256 `f8505db468305374c3c43be7d3b5d251db9ed2dcbcaeda63d35a160e779dcea5`) — Clean-room multi-type chart showcase (stacked column, multi-series line with markers, stacked area, and donut charts with titles, legends, and major gridlines).
  - `native_dtp_brochure_pagelayout.pages` (`235,790` bytes, SHA-256 `dab92588427c7e75e5441614bc0236903357057089c55fccedf98afe2feb72a9`) — Clean-room 2-page Page Layout (DTP) brochure/newsletter with floating text boxes, rotated badge, procedural gradient emblem, semi-transparent callout cards, and divider rules.
  - `native_grouped_shapes_arrows_shadows.pages` (`185,576` bytes, SHA-256 `0eaa8b6a0ce34fb1457aebdc7d2de7f7df3fe42c9d86e15cf1d841b5899849c3`) — Clean-room flowchart/architecture diagram with nested `TSD.GroupArchive` (`3008`) containers, directional arrow connectors, diamond/hexagon/star/callout presets, drop shadows, and semi-transparent overlays.
  - `native_invoice_live_formulas_table.pages` (`183,731` bytes, SHA-256 `c87d1ff95d347ec518e50c789cbdc30c67b260868c2ad6cb82497335adbb8e4d`) — Clean-room commercial invoice table with live `SUM`, `AVERAGE`, and conditional `IF` formulas, currency and percent number formats, header/footer rows, and alternating shading.
  - `native_mixed_portrait_landscape_sections.pages` (`168,715` bytes, SHA-256 `861ac3644563b448bac9e095d0a65b1e8536628351bd26f6f615b9b625bb4c0f`) — Clean-room 3-section document exercising Portrait -> Landscape-authored wide telemetry -> Portrait section breaks with distinct section headers, margins, and wide data table.
  - `native_modern_comments_tracked_changes.pages` (`192,161` bytes, SHA-256 `7ba4f69c04cc79c0653ba43f93b61083ae183e2b5941a00741d847ee69221528`) — Clean-room collaborative review draft with multi-author comments (`2062` highlights / `3056` comment storage) and tracked changes (insertions and deletions).
  - `native_modern_footnotes_endnotes.pages` (`216,796` bytes, SHA-256 `e470cee25034ba5ace8203212d2115cac8949ce5f2487537ad7c97bd4cc0e17a`) — Clean-room multi-page scholarly apparatus fixture with multi-line wrapped footnotes (`f16`), clickable external hyperlinks, and document endnotes.
  - `native_modern_headers_footers_pagenum.pages` (`192,711` bytes, SHA-256 `9e14f59221efdcc77cfe9062f2148ee2849f23138face7b6b3742e480b87fbd3`) — Clean-room 3-page specification with different first-page and mirrored even/odd headers/footers, header/footer rules, and dynamic page-number/page-count smartfields.
  - `native_multilingual_cjk_rtl_bidi.pages` (`245,569` bytes, SHA-256 `546039e25566473a9669759bd438f0c473c4f61b0316603402b4553370759657`) — Clean-room multilingual typography matrix combining Korean, Japanese, Simplified Chinese, Arabic RTL BiDi, Hebrew RTL BiDi, emoji, and mixed Latin/numeral runs.
  - `native_nested_lists_links_callouts.pages` (`215,677` bytes, SHA-256 `f2a28e0afbe83b90e8d92a4712f2b18c391dbb26a226fbade38c4401cbb6ba11`) — Clean-room structured outline with 4-level nested bullets, tiered decimal (`1.1.1.1.`), Roman/Alpha lists, external hyperlinks, and bordered/shaded callout paragraphs.
  - `native_resume_cv_layout.pages` (`252,882` bytes, SHA-256 `2ed4f634c215e8c36855b7e3116dfa6b9b844190df3ee05e23573dfcb4bbbf58`) — Clean-room fictional 1-page resume/CV layout with circular masked procedural avatar, borderless layout tables, right-aligned dot-leader tab stops, and small-caps/tracked headings.

## License Summaries

### MIT Permission Notice
Permission is hereby granted, free of charge, to any person obtaining a copy of these MIT-licensed sample fixture files to deal in the files without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the files, subject to the above copyright notices and this permission notice.

### Apache-2.0 Notice
The Apache Tika test fixtures in `fixtures/samples/apache_tika/` are licensed under the Apache License, Version 2.0 (`https://www.apache.org/licenses/LICENSE-2.0`).
