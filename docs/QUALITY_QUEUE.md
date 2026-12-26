# Visual Parity Worst-Case Quality Queue (`pgx2`)

This tracked queue ranks the lowest-scoring fixtures in `docs/visual-baseline.json` (under zero-resampling fixed-DPI comparison with explicit `<= 2.0pt` physical page-size verification) so rendering engineering focuses on real worst-case defects rather than aggregate averages.

## Round 3 Resolved Items (Before → After, macOS)

| Fixture | Metric | Before (R2) | After (R3) | Root Cause Fixed |
| :--- | :--- | :---: | :---: | :--- |
| `formatting.pages` | `fgSSIM8` / `InkIoU` / `SSIM8` | `0.0772` / `0.1847` / `0.8201` | **`0.6370` / `0.6691` / `0.9338`** | Calibrated `HelveticaNeue <= 12.5pt` leading (`59/64`), decoded `TSWP.ListStyleArchive` label/text indents, fixed top rule offset (`border_offset_pt`) and list marker positioning, preserved paragraph color for styled hyperlinks |
| `kitchen-sink.pages` | `fgSSIM8` / `InkIoU` / `SSIM8` | `0.1022` / `0.2025` / `0.7464` | **`0.5100` / `0.5648` / `0.8806`** | Same `HelveticaNeue <= 12.5pt` leading, top border offset, and list indent fixes |
| `emoji.pages` | `fgSSIM8` / `InkIoU` / `SSIM8` | `0.1317` / `0.2974` / `0.9854` | **`0.5358` / `0.6036` / `0.9929`** | Adjusted emoji line-height expansion (`1.48 -> 1.82`) for `sbix` color emoji runs |
| `apache_tika/testPagesComments.pages` | `fgSSIM8` / `InkIoU` / `SSIM8` | `0.1773` / `0.2626` / `0.7416` | **`0.3851` / `0.4833` / `0.8334`** | Preserved empty paragraphs after Legacy `'09` `<sf:page-start>` breaks and defaulted omitted Legacy `'09` font names to `Helvetica` with zero-line-gap CoreText leading (`75/64`) |
| `apache_tika/testPagesHeadersFooters{AlphaLower,AlphaUpper,RomanUpper,Footnotes}` | `fgSSIM8` / `InkIoU` / `SSIM8` | `0.220` / `0.321` / `0.758` | **`0.427` / `0.507` / `0.833`** | Same Legacy `'09` `page-start` empty-paragraph preservation and `Helvetica` leading calibration |
| `swifttext_Sample.pages` | `fgSSIM8` / `InkIoU` / `SSIM8` | `0.3836` / `0.5165` / `0.9907` | **`0.5296` / `0.6210` / `0.9935`** | `HelveticaNeue <= 12.5pt` leading calibration |

## Active Worst-Case Queue (Sorted by Lowest `fgSSIM8` / `SSIM8`)

| Priority | Fixture | Linux CI (`Carlito` bundled) `SSIM8` / `fgSSIM8` / `InkIoU` | macOS System Fonts `SSIM8` / `fgSSIM8` / `InkIoU` | Primary Root Cause | Next Engineering Action |
| :---: | :--- | :---: | :---: | :--- | :--- |
| **P1** | `apache_tika/testPages2013.pages` | `0.6404` / `0.0455` / `0.2128` | `0.6330` / `0.0783` / `0.2701` | Native `Courier.ttc` loading and `TST.TableStyleArchive` grid-border + non-banded decoding landed (`+0.0002` SSIM, `+0.0004` fgSSIM); remaining gap is `LucidaGrande 13pt` vs preview fallback metrics in paragraphs 1–4 and `~4px` top baseline alignment | Calibrate `TSWP.LineSpacingArchive` field 3 (`baselineRule = 0.8`) and top-of-page baseline offset |
| **P2** | `iwaread_go-magnetar.pages` | `0.5969` / `0.0790` / `0.1256` | `0.6703` / `0.2184` / `0.2654` | Inline code chips (`.md`, `.txt`, etc.) use padded background pills whose horizontal padding and `Menlo-Regular` advance differ slightly from macOS system text layout, causing earlier wrap on `Supported file formats:` and vertical compression across bullet items | Decode exact `TSWP.CharacterStylePropertiesArchive` background inset/tracking and calibrate `Menlo-Regular` + list `spaceAfter` interaction |
| **P3** | `apache_tika/testPagesHeadersFootersRomanLower.pages` | `0.5086` / `0.0340` / `0.1590` (`Thumbnail.jpg`) | `0.7448` / `0.4026` / `0.5111` (`qlmanage`) | Native `Courier.ttc` improved `fgSSIM8` (`0.3994 -> 0.4026`); Legacy `'09` document lacks `QuickLook/Preview.pdf` (only low-res `QuickLook/Thumbnail.jpg` on Linux or `qlmanage` 512px render on macOS); top header/body vertical gap is `~2px` tighter than reference | Calibrate Legacy `'09` header-to-body top margin offset in `pgx2-legacy09` when `header_text` is non-empty |
| **P4** | `apache_tika/testPagesComments.pages` | `0.6708` / `0.0327` / `0.1036` | `0.8343` / `0.3880` / `0.4858` | Native `Courier.ttc` improved `fgSSIM8` (`0.3851 -> 0.3880`) across all 6 Tika Legacy `'09` variants; remaining `-2px` vertical drift on Page 2 `IBM Content Analytics` body paragraphs | Refine Legacy `'09` `LucidaGrande` 13pt to `Helvetica` 12pt paragraph transition spacing |
| **P5** | Linux Bundled-Font Gap (`Carlito` vs macOS System Fonts) | `0.7800` / `0.1322` / `0.2651` (19 fixtures / 18 unique / 25 pages) | `0.8757` / `0.4801` / `0.5800` (20 fixtures / 19 unique / 26 pages) | Bundled SIL OFL `Carlito` (Calibri-metric Latin sans) lacks CJK Hangul (`AppleSDGothicNeo`), `HelveticaNeue`, and color emoji (`AppleColorEmoji`) metrics present in reference viewer previews | Evaluate optional metric-compatible OFL sans/CJK fallback tables (zero third-party runtime deps) for headless Linux rendering |

## Ratchet Policy

- `scripts/visual_parity_apple_pages.py --write-baseline docs/visual-baseline.json` enforces a **monotonic baseline guard**: it refuses to drop any fixture or lower any existing per-document or per-page `window_ssim_8x8`, `fg_window_ssim_8x8`, or `ink_iou` unless `--allow-regression --reason "..."` is explicitly passed for an audited trade-off.
- Every fixture in `docs/visual-baseline.json` must also pass the **absolute physical page-size gate** (`|gen_w_pt - ref_w_pt| <= 2.0pt` and `|gen_h_pt - ref_h_pt| <= 2.0pt` on both fixed-DPI PNG and exported PDF `pdfinfo` MediaBox).
