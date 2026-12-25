# Spec 02: IWA Protobuf Wire Framing & Pages Object Graph

## 1. Object Framing Inside Decompressed `.iwa` Stream
Concatenated objects back-to-back until EOF:
`[varint archive_info_len] [TSP.ArchiveInfo bytes] [Message 0 bytes] ... [Message k bytes]`

- `TSP.ArchiveInfo`: `#1 identifier` (varint `u64`), `#2 message_infos` (repeated LEN `TSP.MessageInfo`).
- `TSP.MessageInfo`: `#1 type` (varint `u32`), `#2 version` (packed varint `u32`), `#3 length` (varint `u32`), `#4 field_infos` (LEN, passthrough), `#5 object_references` (packed varint `u64`), `#6 data_references` (packed varint `u64`).
- `TSP.Reference`: `#1 identifier` (varint `u64`).

## 2. Core Pages Message Types & Invariants
- `11006` `TSP.PackageMetadata` (`Index/Metadata.iwa`): `#1 last_object_identifier` must be `>=` every allocated object ID; `#3 components` (`#1 id`, `#2 preferred_locator`, `#6 external_references`, `#7 data_references`); `#4 datas`.
- `10000` `TP.DocumentArchive` (`Index/Document.iwa`): `#2 stylesheet` ref, `#4 body_storage` ref, `#15 super` (`TSA.DocumentArchive`, required Pages discriminator), `#30/#31` `page_width`/`page_height` (`f32`), `#32..=#35` `left/right/top/bottom_margin` (`f32`).
- `401` `TSS.StylesheetArchive` (`Index/DocumentStylesheet.iwa`): `#1 styles` refs, `#2 identifier_to_style_map`, `#5 parent_to_children_style_map`.
- `2022` `TSWP.ParagraphStyleArchive`: `#1 super` (`TSS.StyleArchive`: `#1 name`, `#2 style_identifier`, `#3 parent`, `#4 is_variation`), `#12 para_properties` (`#1 alignment`: `0`=left, `1`=right, `2`=center, `3`=justified, `4`=natural; `#7 first_line_indent` `f32`; `#10 keep_with_next` bool; `#14 page_break_before` bool; `#20/#21` `space_after`/`space_before` `f32`; `#26 widow_control` bool).
- `2021` `TSWP.CharacterStyleArchive`: `#1 super`, `#11 char_properties` (`#1 bold`, `#2 italic`, `#3 font_size` `f32`, `#5 font_name` string, `#11 underline`, `#12 strikethru`).
- `2001` `TSWP.StorageArchive`: `#1 kind` (`0`=BODY), `#2 style_sheet` ref, `#3 text` (UTF-8 string), `#5 table_para_style`, `#7 table_list_style`, `#8 table_char_style`, `#9 table_attachment` (`U+FFFC` anchor), `#11 table_smartfield`, `#14 table_para_starts`, `#16 table_footnote`.
- **Critical Offset Invariant**: `#3 text` is encoded as UTF-8 bytes on the wire, whereas every `character_index` in `#5..=#28` attribute tables counts **UTF-16 code units**.
