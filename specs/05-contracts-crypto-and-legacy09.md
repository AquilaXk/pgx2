# Spec 05: Engine Contracts (`pgx2-contracts`), `.iwpv2` Cryptography (`pgx2-crypto`), & Legacy Pages `'09` XML (`pgx2-legacy09`)

## 1. Foundational Contracts & Fixed-Point Algebra (`pgx2-contracts`)
- **Dual Exact Coordinate Units**:
  - `Q26Pt` (`i32` in units of `1/64` pt, range `+-33,554,431` pt) for subpixel layout scanlines and DPI snapping (`px = round(pt * dpi / 72)`).
  - `PgMicroPt` (`i64` in units of `1/7200` inch = `1/100` pt) for lossless cross-format conversion between modern IWA (`f32` pt), Pages `'09` XML (`sl:page-width`, `sfa:x`, `sfa:w` in pt), PDF 1.7 user units, and OOXML `twips`/`EMU` (`1 pt = 100 micro-pt = 20 twips = 12,700 EMU`).
  - `Affine2DQ26`: Fixed-point `2x3` affine transformation matrix `[a, b, c, d, tx, ty]` in Q16.16/Q26.6 with 1,024-entry quadrant `sin`/`cos` integer table supporting exact bounding-box projection for rotated `TSD` / `SFD` drawables (`sf:angle` in `[0, 360)` degrees).
- **Deterministic Resource & Security Budgets (`SecurityBudget`)**:
  - `max_zip_entries = 10,000`, `max_entry_bytes = 64 MiB`, `max_total_bytes = 256 MiB`.
  - `max_pbkdf2_iterations = 2,000,000` (guards against malicious `.iwpv2` iteration DoS while permitting standard `4,000`..`600,000` counts).
  - `max_xml_depth = 256`, `max_xml_nodes = 1,000,000`, `max_idref_hops = 32` (guards against cyclic `sfa:IDREF` expansion bombs).
- **Container Format Classification (`ContainerFormatKind`)**:
  - Classifies raw byte streams or bundle paths without full decompression into `ModernIwaFlatZip`, `ModernIwaNestedZip`, `ModernIwaPackageDir`, `EncryptedIwpv2Zip`, `LegacyPages09XmlZip`, `LegacyPages09XmlGzZip`, `LegacyPages09PackageDir`, or `MacOsAlias`.

## 2. Clean-Room Apple iWork Cryptographic Specification (`pgx2-crypto`)
- **Primitives**:
  - FIPS 180-4 SHA-1 (`20`-byte digest, `64`-byte block) with **Midstate Caching (`Sha1Midstate`)**: precomputes the 5-word `(h0..h4)` state after compressing `key ^ ipad` (`0x36`) and `key ^ opad` (`0x5C`), reducing 100,000-iteration PBKDF2-HMAC-SHA1 from `400,000` to `200,002` SHA-1 block compressions.
  - FIPS 180-4 SHA-256 (`32`-byte digest, `64`-byte block), `HmacSha1`, `HmacSha256`, RFC 8018 `pbkdf2_hmac_sha1` and `pbkdf2_hmac_sha256`.
  - FIPS 197 AES-128 (`10` rounds) and AES-256 (`14` rounds) using compile-time `const` 32-bit `Te0..Te3` / `Td0..Td3` tables, AES-CBC mode, constant-time PKCS#7 padding verification, and RFC 3394 AES Key Wrap / Unwrap (`A0 = 0xA6A6A6A6A6A6A6A6`).
- **`.iwpv2` 104-Byte Password Verifier Structure (Little-Endian)**:
  - `0..2`: `version: u16` (`2` for Pages 5.0+ / iWork `'13+`; `1` for legacy iWork `'09`).
  - `2..4`: `format: u16` (`1`).
  - `4..8`: `iterations: u32` (typically `100,000` for `.iwpv2`, `4,000` for legacy `'09`).
  - `8..24`: `salt: [u8; 16]` (for legacy `'09` `version == 1`, 8-byte ASCII `"someSalt"` padded/sliced per verifier version).
  - `24..40`: `iv: [u8; 16]`.
  - `40..104`: `check_ciphertext: [u8; 64]`.
- **Key Derivation & Verification**:
  - Derive 16-byte `key = PBKDF2-HMAC-SHA1(password.as_bytes(), &salt, iterations, 16)` (non-empty UTF-8 password required).
  - Decrypt `check_ciphertext` (`64` bytes, 4 AES blocks, raw CBC with `iv`, no PKCS#7 padding) -> `check_plain[0..64]`.
  - Password is valid iff `constant_time_eq(SHA256(&check_plain[0..32]), &check_plain[32..64]) == true`.
  - Reference test vector: `version=2, format=1, iterations=100000`, `password="Biscuit1987"`, `salt=762bb8ba157d243841841407dc4d4efb`, `iv=c7766893aad3789cb5710eb53f6c94da` -> `key=43a463e010f16bc9f19f37094793c37f`, `SHA256(plain[0..32])[0..16]=8b3b774a2171834f30bc0e91cfa43750`.
- **Per-Member Stream Encryption & Decryption**:
  - Unencrypted members preserved in cleartext: `.iwpv2`, `.iwph` (optional UTF-8 password hint), `Metadata/Properties.plist`, `Metadata/DocumentIdentifier`.
  - Encrypted members (`Index/*.iwa`, `Index.zip`, `Data/*`, `Metadata/BuildVersionHistory.plist`, `preview*.jpg`):
    - Layout: `iv (16 bytes) || aes128_cbc_pkcs7(key, iv, nonce_prefix_16 || content) || trailer_20 (20 bytes)`.
    - On decryption: require `member.len() >= 52` and `(member.len() - 36) % 16 == 0`; strip trailing 20 bytes, AES-128-CBC decrypt `member[16 .. member.len() - 20]` with `iv = &member[0..16]`, validate and strip PKCS#7 padding (`1..=16`), verify `decrypted.len() >= 16`, and return `decrypted[16..]` as member content.
    - On encryption: derive deterministic or caller-supplied per-member `iv_16` and `nonce_prefix_16`, encrypt `nonce_prefix_16 || content` with AES-128-CBC + PKCS#7 padding, and append `HMAC-SHA1(key, iv_16 || ciphertext)` as the 20-byte trailer.
- **Selective Member Decryption (Query Optimizer Integration)**:
  - Encrypted `.pages` archives encrypt each ZIP member independently. On metadata, text-only, or single-page viewport queries, `pgx2-query` decrypts only required `Index/*.iwa` members and prunes AES-CBC decryption of unreferenced `Index/Tables/*.iwa` and `Data/*` blobs.

## 3. Clean-Room Legacy Pages `'09` XML Specification (`pgx2-legacy09`)
- **Compression (`gzip` & DEFLATE)**:
  - Pages `'09` bundles store `index.xml.gz` (RFC 1952 gzip wrapping RFC 1951 DEFLATE) or uncompressed `index.xml`, either inside a single-file ZIP archive or a `.pages/` bundle directory.
  - Clean-room SWAR LZ77 hash-chain DEFLATE encoder + RFC 1952 gzip wrapper/unwrapper verifies `0x1F 0x8B 0x08` header, optional `FEXTRA`/`FNAME`/`FCOMMENT`/`FHCRC` flags, IEEE CRC-32, and 32-bit `ISIZE`.
- **Pages `'09` XML Schema Hierarchy (`sl`, `sf`, `sfa`, `xsi` namespaces)**:
  - Root `<sl:document>` containing:
    - `<sl:slprint-info sl:page-width="..." sl:page-height="...">` and `<sf:page-margins sf:top="..." sf:left="..." sf:bottom="..." sf:right="..." sf:header="..." sf:footer="..."/>`.
    - `<sf:metadata>` (`sf:title`, `sf:authors`, `sf:keywords`, `sf:comment`).
    - `<sf:stylesheet sfa:ID="...">` with `<sf:styles>` and `<sf:anon-styles>` defining `sf:paragraphstyle`, `sf:characterstyle`, `sf:layoutstyle` (`sf:columns`), `sf:sectionstyle`, `sf:liststyle`, and `sf:graphic-style` (`sf:fill`, `sf:stroke`, `sf:shadow`, `sf:opacity`, `sf:external-text-wrap`), linked via `sfa:ID`, `sf:ident`, `sf:parent-ident`, and `*-ref` `sfa:IDREF` pointers.
    - `<sf:headers>` and `<sf:footers>` (`<sf:text-storage sf:kind="header"|"footer">`).
    - `<sl:drawables>` -> `<sl:page-group sl:page="N">` -> `<sf:drawable-shape>` / `<sf:shape>` / `<sf:image>` / `<sf:line>` with `<sf:geometry>`, `<sf:style>`, `<sf:path>` (`sf:bezier sfa:path`), and `<sf:text>` (`<sf:text-storage sf:kind="textbox">`).
    - `<sf:text-storage sf:kind="body">` containing `<sf:attachments>` (`sf:tabular-info` / `sf:tabular-model` / `sf:grid` / `sf:datasource` tables and `sf:image` / `sf:drawable-shape` inline attachments), `<sf:footnotes>` (`<sf:text-storage sf:kind="footnote">` split by `<sf:footnotebr/>`), and `<sf:text-body>` (`<sf:section>` -> `<sf:layout>` -> `<sf:p>` -> text, `<sf:span>`, `<sf:tab/>`, `<sf:br/>`, `<sf:pgbr/>`, `<sf:sectbr/>`, `<sf:layoutbr/>`, `<sf:link href="...">`, `<sf:footnote>`, `<sf:page-number/>`, `<sf:page-count/>`, `<sf:date-time>`, `<sf:attachment-ref sfa:IDREF="..."/>`).
- **Bidirectional IWA Migration**:
  - `migrate_pages09_to_iwa`: Maps `Pages09Document` into `pgx2_model::PagesDocument` (preserving page geometry, margins, headers/footers, paragraph & character styles, multi-column sections, lists, hyperlinks, footnotes, tables, media binaries, and floating shapes).
  - `export_iwa_to_pages09`: Serializes `pgx2_model::PagesDocument` into a valid `<sl:document>` `index.xml.gz` ZIP package.
