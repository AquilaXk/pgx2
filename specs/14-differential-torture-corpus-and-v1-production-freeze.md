# Spec 14: Differential Torture Corpus, Fail-Closed Mutation Fuzzer & `v1.0.0` Production Freeze

## 1. Scope & `v1.0.0` Acceptance Bar
Wave 10 freezes the clean-room IWA (`.pages`) archive engine at `v1.0.0` (ABI `0x0100_0000`, 27 workspace crates) by pairing the permissive upstream corpus `.pages` sample fixtures with `pgx2-corpus`, a deterministic structure-aware adversarial mutation fuzzer, differential roundtrip invariant verifier, and host office shell selective-layer integration auditor.

## 2. Deterministic Structure-Aware Mutation Operators (`pgx2-corpus`)
Seeded by a deterministic `SplitMix64` PRNG, `MutationCampaign` exercises twelve adversarial fault classes across Snappy, Protobuf wire, ZIP container, `.iwpv2` HMAC-SHA1/AES-128-CBC envelopes, IEEE 754-2008 `BID128` cells, and XML/HTML5 parsers:
1. `SnappyVarintInflationBomb`: Oversized chunk length varints (`> 4 MiB` per chunk / `> 64 MiB` cumulative).
2. `SnappyInvalidCopyOffset`: Zero or out-of-window back-reference offsets.
3. `WireDeepNestedSubmessage`: Recursive length-delimited submessages exceeding `MAX_WIRE_NESTING_DEPTH` (`32`).
4. `WireTruncatedLengthDelimited`: Truncated `wt=2` payload lengths testing `checked_add` guards.
5. `ZipCentralDirLfhMismatch`: Divergent Local File Header and Central Directory sizes/CRCs.
6. `ZipOverlappingEntries`: Overlapping LFH byte intervals and `> 100:1` compression ratios.
7. `ZipMacOsBundlePrefixWrap`: `Document.pages/` and `Template.template/` single-folder prefix wrapping.
8. `Iwpv2CiphertextTamper`: Single-bit flips across encrypted `.iwa` payload and 20-byte `HMAC-SHA1` trailer (`PGX2-C010`).
9. `XmlDtdEntityInjection`: `<!DOCTYPE ... [<!ENTITY ...>]>` XXE/billion-laughs payloads in Pages '09 XML, HTML5, DOCX, and EPUB3.
10. `Bid128NonCanonicalSignificand`: Non-canonical IEEE 754-2008 `BID128` significands (`> 9_999_999_999_999_999_999_999_999_999_999_999`).
11. `HeicAndPdfMediaPassthrough`: Embedded ISO-BMFF `ftypheic` (`ispe` + `irot`) and `%PDF-1.7` (`/MediaBox`) media assets.
12. `TruncatedRandomSlice`: Arbitrary prefix truncations across real `.pages` archives.

Every mutated input must complete without panicking (`0` panics under `catch_unwind`) and either decode within `SecurityBudget` or fail closed with a typed `Pgx2Diagnostic`.

## 3. Differential Roundtrip & Host Office Shell Boundary Contract
`DifferentialCorpusAuditor` verifies across all 6 real `.pages` fixtures:
- Non-destructive clean-slot byte identity (`ComponentSlot::Clean` + `ArchiveObject::untouched_frame` + `RawField::original_wire_bytes`) on unedited `.iwa` components.
- IWA archive schema IDs (`10000`, `10011`, `10012`, `10143`, `2001`, `2015`, `2240`, `212`, `3005`, `3009`, `5000`, `5002`, `5021`, `6004`, `6006`, `6305`, `6306`).
- Semantic preservation across DOCX, HTML5, EPUB 3.3, PDF 1.7, and Pages '09 XML bridges.
