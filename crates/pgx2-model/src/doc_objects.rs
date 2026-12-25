#![forbid(unsafe_code)]

//! `PagesDocument` body storage, media, tables, charts, equations, and annotations.

use crate::*;
use pgx2_container::{fnv1a_64, ComponentSlot};
use pgx2_wire::{
    decode_reference, encode_reference, ArchiveObject, ObjectId, RawMessage, WireError,
};
use std::collections::BTreeMap;

impl PagesDocument {
    /// Executes `read_body_snapshot` on `PagesDocument`.
    pub fn read_body_snapshot(&self) -> Result<BodyStorageSnapshot, ModelError> {
        let doc_slot = self
            .package
            .iwa_components
            .get("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?;
        let owned_objs;
        let objs: &[ArchiveObject] = match doc_slot {
            ComponentSlot::Clean(raw) => {
                owned_objs = pgx2_wire::decode_iwa_objects(raw)?;
                &owned_objs
            }
            ComponentSlot::Decoded { objects, .. } => objects.as_slice(),
        };
        let storage = objs
            .iter()
            .find(|o| o.id == self.body_storage_id && o.primary_type() == Some(MSG_STORAGE))
            .ok_or(ModelError::MissingBodyStorage)?;
        let msg = storage
            .primary_message()
            .ok_or(ModelError::MissingBodyStorage)?;

        let mut text = String::new();
        for chunk in msg.get_all_bytes(3) {
            let s = std::str::from_utf8(chunk).map_err(|_| WireError::InvalidUtf8)?;
            text.push_str(s);
        }
        let utf16_len = text.encode_utf16().count() as u32;

        let decode_opt = |f: u32| -> Result<Vec<StyleRun>, WireError> {
            match msg.get_bytes(f) {
                Some(b) => decode_object_attribute_table(b),
                None => Ok(Vec::new()),
            }
        };

        let para_runs = decode_opt(5)?;
        let para_data = match msg.get_bytes(6) {
            Some(b) => decode_para_data_table(b)?,
            None => Vec::new(),
        };
        let list_runs = decode_opt(7)?;
        let char_runs = decode_opt(8)?;
        let attachment_runs = decode_opt(9)?;
        let smartfield_runs = decode_opt(11)?;
        let column_runs = decode_opt(12)?;
        let para_starts = match msg.get_bytes(14) {
            Some(b) => decode_para_data_table(b)?,
            None => Vec::new(),
        };
        let footnote_runs = decode_opt(16)?;
        let section_runs = decode_opt(17)?;
        let insertion_runs = decode_opt(21)?;
        let deletion_runs = decode_opt(22)?;
        let comment_runs = decode_opt(23)?;

        for r in para_runs
            .iter()
            .chain(char_runs.iter())
            .chain(list_runs.iter())
            .chain(attachment_runs.iter())
            .chain(smartfield_runs.iter())
            .chain(column_runs.iter())
            .chain(footnote_runs.iter())
            .chain(section_runs.iter())
            .chain(insertion_runs.iter())
            .chain(deletion_runs.iter())
            .chain(comment_runs.iter())
        {
            if r.utf16_index > utf16_len && utf16_len > 0 {
                return Err(ModelError::InvalidUtf16RunBounds {
                    run_index: r.utf16_index,
                    utf16_len,
                });
            }
        }

        Ok(BodyStorageSnapshot {
            text,
            para_runs,
            char_runs,
            list_runs,
            attachment_runs,
            smartfield_runs,
            column_runs,
            footnote_runs,
            section_runs,
            insertion_runs,
            deletion_runs,
            comment_runs,
            para_data,
            para_starts,
        })
    }

    /// Executes `write_body_snapshot` on `PagesDocument`.
    pub fn write_body_snapshot(&mut self, snap: &BodyStorageSnapshot) -> Result<(), ModelError> {
        let utf16_len = snap.text.encode_utf16().count() as u32;
        for r in snap
            .para_runs
            .iter()
            .chain(snap.char_runs.iter())
            .chain(snap.list_runs.iter())
            .chain(snap.attachment_runs.iter())
            .chain(snap.smartfield_runs.iter())
            .chain(snap.column_runs.iter())
            .chain(snap.footnote_runs.iter())
            .chain(snap.section_runs.iter())
            .chain(snap.insertion_runs.iter())
            .chain(snap.deletion_runs.iter())
            .chain(snap.comment_runs.iter())
        {
            if r.utf16_index > utf16_len && utf16_len > 0 {
                return Err(ModelError::InvalidUtf16RunBounds {
                    run_index: r.utf16_index,
                    utf16_len,
                });
            }
        }
        let body_id = self.body_storage_id;
        let objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .decode_mut()?;
        let storage = objs
            .iter_mut()
            .find(|o| o.id == body_id)
            .ok_or(ModelError::MissingBodyStorage)?;
        let msg = storage
            .primary_message_mut()
            .ok_or(ModelError::MissingBodyStorage)?;

        if snap.text.is_empty() {
            msg.remove_field(3);
        } else {
            msg.set_str(3, &snap.text);
        }
        msg.set_bytes(5, encode_object_attribute_table(&snap.para_runs));

        let set_or_clear_runs = |m: &mut RawMessage, field: u32, runs: &[StyleRun]| {
            if runs.is_empty() {
                m.remove_field(field);
            } else {
                m.set_bytes(field, encode_object_attribute_table(runs));
            }
        };
        set_or_clear_runs(msg, 7, &snap.list_runs);
        set_or_clear_runs(msg, 8, &snap.char_runs);
        set_or_clear_runs(msg, 9, &snap.attachment_runs);
        set_or_clear_runs(msg, 11, &snap.smartfield_runs);
        set_or_clear_runs(msg, 12, &snap.column_runs);
        set_or_clear_runs(msg, 16, &snap.footnote_runs);
        set_or_clear_runs(msg, 17, &snap.section_runs);
        set_or_clear_runs(msg, 21, &snap.insertion_runs);
        set_or_clear_runs(msg, 22, &snap.deletion_runs);
        set_or_clear_runs(msg, 23, &snap.comment_runs);

        if snap.para_data.is_empty() {
            msg.remove_field(6);
        } else {
            msg.set_bytes(6, encode_para_data_table(&snap.para_data));
        }
        if snap.para_starts.is_empty() {
            msg.remove_field(14);
        } else {
            msg.set_bytes(14, encode_para_data_table(&snap.para_starts));
        }
        Ok(())
    }

    /// Executes `body_text_and_runs` on `PagesDocument`.
    pub fn body_text_and_runs(&self) -> Result<(String, Vec<StyleRun>, Vec<StyleRun>), ModelError> {
        let snap = self.read_body_snapshot()?;
        Ok((snap.text, snap.para_runs, snap.char_runs))
    }

    /// Executes `write_body_text_and_runs` on `PagesDocument`.
    pub fn write_body_text_and_runs(
        &mut self,
        new_text: &str,
        para_runs: &[StyleRun],
        char_runs: &[StyleRun],
    ) -> Result<(), ModelError> {
        let mut snap = self.read_body_snapshot()?;
        snap.text = new_text.to_string();
        snap.para_runs = para_runs.to_vec();
        snap.char_runs = char_runs.to_vec();
        self.write_body_snapshot(&snap)
    }

    /// Executes `allocate_object_id` on `PagesDocument`.
    pub fn allocate_object_id(&mut self) -> Result<ObjectId, ModelError> {
        let meta_objs = self
            .package
            .iwa_components
            .get_mut("Index/Metadata.iwa")
            .ok_or(ModelError::MissingPackageMetadata)?
            .decode_mut()?;
        let meta = meta_objs
            .iter_mut()
            .find(|o| o.primary_type() == Some(MSG_PACKAGE_METADATA))
            .ok_or(ModelError::MissingPackageMetadata)?;
        let msg = meta
            .primary_message_mut()
            .ok_or(ModelError::MissingPackageMetadata)?;
        let next = msg.get_varint(1).unwrap_or(1000) + 1;
        msg.set_varint(1, next);
        Ok(ObjectId(next))
    }

    /// Executes `register_media_asset` on `PagesDocument`.
    pub fn register_media_asset(
        &mut self,
        file_name: &str,
        bytes: Vec<u8>,
    ) -> Result<u64, ModelError> {
        let digest_64 = fnv1a_64(&bytes);
        let mut digest20 = [0u8; 20];
        digest20[..8].copy_from_slice(&digest_64.to_le_bytes());
        digest20[8..16].copy_from_slice(&(bytes.len() as u64).to_le_bytes());

        let data_id = self.allocate_object_id()?.0;
        self.package
            .raw_assets
            .insert(format!("Data/{}", file_name), bytes);

        let meta_objs = self
            .package
            .iwa_components
            .get_mut("Index/Metadata.iwa")
            .ok_or(ModelError::MissingPackageMetadata)?
            .decode_mut()?;
        let meta = meta_objs
            .iter_mut()
            .find(|o| o.primary_type() == Some(MSG_PACKAGE_METADATA))
            .ok_or(ModelError::MissingPackageMetadata)?;
        let msg = meta
            .primary_message_mut()
            .ok_or(ModelError::MissingPackageMetadata)?;

        let mut datas: Vec<Vec<u8>> = msg
            .get_all_bytes(4)
            .into_iter()
            .map(|b| b.to_vec())
            .collect();
        let mut info = RawMessage::default();
        info.set_varint(1, data_id);
        info.set_bytes(2, digest20.to_vec());
        info.set_str(3, file_name);
        datas.push(info.encode());
        msg.replace_repeated_bytes(4, datas);

        Ok(data_id)
    }

    /// Executes `media_data_names` on `PagesDocument`.
    pub fn media_data_names(&mut self) -> Result<BTreeMap<u64, String>, ModelError> {
        let mut map = BTreeMap::new();
        let meta_slot = match self.package.iwa_components.get_mut("Index/Metadata.iwa") {
            Some(s) => s,
            None => return Ok(map),
        };
        for obj in meta_slot.ensure_decoded()? {
            if obj.primary_type() == Some(MSG_PACKAGE_METADATA) {
                if let Some(msg) = obj.primary_message() {
                    for db in msg.get_all_bytes(4) {
                        let d = RawMessage::decode(db)?;
                        let id = d.get_varint(1).unwrap_or(0);
                        let preferred = d.get_str(4)?.unwrap_or("");
                        let fallback = d.get_str(3)?.unwrap_or("");
                        let name = if !preferred.is_empty() {
                            preferred.to_string()
                        } else {
                            fallback.to_string()
                        };
                        map.insert(id, name);
                    }
                }
            }
        }
        Ok(map)
    }

    /// Executes `upsert_document_objects` on `PagesDocument`.
    pub fn upsert_document_objects(
        &mut self,
        new_objs: Vec<ArchiveObject>,
    ) -> Result<(), ModelError> {
        self.meta_generation = self.meta_generation.wrapping_add(1);
        let doc_objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .decode_mut()?;
        for obj in new_objs {
            if let Some(pos) = doc_objs.iter().position(|x| x.id == obj.id) {
                doc_objs[pos] = obj;
            } else {
                doc_objs.push(obj);
            }
        }
        Ok(())
    }

    /// Executes `upsert_stylesheet_style` on `PagesDocument`.
    pub fn upsert_stylesheet_style(&mut self, style_obj: ArchiveObject) -> Result<(), ModelError> {
        self.meta_generation = self.meta_generation.wrapping_add(1);
        let sid = style_obj.id;
        let ss_id = self.stylesheet_id;
        let ss_objs = self
            .package
            .iwa_components
            .get_mut("Index/DocumentStylesheet.iwa")
            .ok_or(ModelError::MissingStylesheet)?
            .decode_mut()?;
        if let Some(ss_root) = ss_objs.iter_mut().find(|o| o.id == ss_id) {
            if let Some(msg) = ss_root.primary_message_mut() {
                let mut refs: Vec<Vec<u8>> = msg
                    .get_all_bytes(1)
                    .into_iter()
                    .map(|b| b.to_vec())
                    .collect();
                let encoded_ref = encode_reference(sid);
                if !refs.iter().any(|r| r == &encoded_ref) {
                    refs.push(encoded_ref);
                    msg.replace_repeated_bytes(1, refs);
                }
            }
        }
        if let Some(pos) = ss_objs.iter().position(|o| o.id == sid) {
            ss_objs[pos] = style_obj;
        } else {
            ss_objs.push(style_obj);
        }
        Ok(())
    }

    /// Executes `tables` on `PagesDocument`.
    pub fn tables(&mut self) -> Result<Vec<PagesTable>, ModelError> {
        let snap = self.read_body_snapshot()?;
        let _ = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        self.ensure_calculation_engine_decoded()?;

        let mut floating_candidates: Vec<(u32, ObjectId)> = Vec::new();
        {
            let initial_map = self.decoded_object_map();
            let fd_id = initial_map
                .values()
                .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
                .and_then(|root| root.primary_message())
                .and_then(|rm| rm.get_bytes(3))
                .and_then(|b| decode_reference(b).ok());
            if let Some(fid) = fd_id {
                if let Some(fd_obj) = initial_map.get(&fid) {
                    if fd_obj.primary_type() == Some(MSG_FLOATING_DRAWABLES) {
                        if let Some(fd_msg) = fd_obj.primary_message() {
                            for grp_b in fd_msg.get_all_bytes(1) {
                                if let Ok(grp) = RawMessage::decode(grp_b) {
                                    let page_index = grp.get_varint(1).unwrap_or(0) as u32;
                                    for tag in [3u32, 2u32, 4u32] {
                                        for ref_b in grp.get_all_bytes(tag) {
                                            let mut added = false;
                                            if let Ok(sid) = decode_reference(ref_b) {
                                                if sid.0 > 0 {
                                                    floating_candidates.push((page_index, sid));
                                                    added = true;
                                                }
                                            }
                                            if !added {
                                                if let Ok(sub) = RawMessage::decode(ref_b) {
                                                    for sub_tag in [1u32, 2u32] {
                                                        for sb in sub.get_all_bytes(sub_tag) {
                                                            if let Ok(sid) = decode_reference(sb) {
                                                                if sid.0 > 0 {
                                                                    floating_candidates
                                                                        .push((page_index, sid));
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        for &(_, cand_id) in &floating_candidates {
            let _ = self.ensure_component_for_object(cand_id);
        }

        let has_inline_attachments = snap.attachment_runs.iter().any(|r| r.style_id.is_some());
        if !has_inline_attachments && floating_candidates.is_empty() {
            return Ok(Vec::new());
        }

        let collect_table_deps = |info: &ArchiveObject,
                                  obj_map: &BTreeMap<ObjectId, &ArchiveObject>,
                                  deps: &mut Vec<ObjectId>| {
            if info.primary_type() != Some(MSG_TABLE_INFO) {
                return;
            }
            if let Some(mid) = info
                .primary_message()
                .and_then(|m| m.get_bytes(2))
                .and_then(|b| decode_reference(b).ok())
            {
                deps.push(mid);
                if let Some(mobj) = obj_map.get(&mid) {
                    if let Some(ds_b) = mobj.primary_message().and_then(|m| m.get_bytes(4)) {
                        if let Ok(ds) = RawMessage::decode(ds_b) {
                            for dtag in [1u32, 2, 4, 5, 6, 11, 12, 16] {
                                if let Some(fb) = ds.get_bytes(dtag) {
                                    if let Ok(did) = decode_reference(fb) {
                                        deps.push(did);
                                    }
                                    if let Ok(sub) = RawMessage::decode(fb) {
                                        for rb in sub.get_all_bytes(2) {
                                            if let Ok(bid) = decode_reference(rb) {
                                                deps.push(bid);
                                            }
                                        }
                                    }
                                }
                            }
                            if let Some(rt_id) =
                                ds.get_bytes(17).and_then(|b| decode_reference(b).ok())
                            {
                                deps.push(rt_id);
                            }
                            if let Some(ts_b) = ds.get_bytes(3) {
                                if let Ok(ts) = RawMessage::decode(ts_b) {
                                    for te_b in ts.get_all_bytes(1) {
                                        if let Ok(te) = RawMessage::decode(te_b) {
                                            if let Some(tid) = te
                                                .get_bytes(2)
                                                .and_then(|b| decode_reference(b).ok())
                                            {
                                                deps.push(tid);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        };

        let mut dependency_ids = Vec::new();
        {
            let initial_map = self.decoded_object_map();
            for run in &snap.attachment_runs {
                if let Some(att_id) = run.style_id {
                    if let Some(att) = initial_map.get(&att_id) {
                        if let Some(info_id) = att
                            .primary_message()
                            .and_then(|m| m.get_bytes(1))
                            .and_then(|b| decode_reference(b).ok())
                        {
                            if let Some(info) = initial_map.get(&info_id) {
                                collect_table_deps(info, &initial_map, &mut dependency_ids);
                            }
                        }
                    }
                }
            }
            for &(_, cand_id) in &floating_candidates {
                if let Some(info) = initial_map.get(&cand_id) {
                    collect_table_deps(info, &initial_map, &mut dependency_ids);
                }
            }
        }

        for dep in dependency_ids {
            let _ = self.ensure_component_for_object(dep);
        }

        let map = self.decoded_object_map();
        let mut out = Vec::new();
        let mut seen_info_ids = std::collections::BTreeSet::new();
        for run in &snap.attachment_runs {
            if let Some(att_id) = run.style_id {
                if let Some(tbl) = decode_table_from_objects(att_id, run.utf16_index, &map)? {
                    if seen_info_ids.insert(tbl.table_info_id) {
                        out.push(tbl);
                    }
                }
            }
        }
        for &(page_index, cand_id) in &floating_candidates {
            if seen_info_ids.contains(&cand_id) {
                continue;
            }
            if let Some(tbl) =
                decode_table_from_info_object(cand_id, cand_id, 0, Some(page_index), &map)?
            {
                if seen_info_ids.insert(tbl.table_info_id) {
                    out.push(tbl);
                }
            }
        }
        Ok(out)
    }

    /// Executes `register_floating_table` on `PagesDocument`.
    pub fn register_floating_table(
        &mut self,
        table: &PagesTable,
        page_index: u32,
    ) -> Result<(), ModelError> {
        let mut copy = table.clone();
        if copy.ext.floating_pos_pt.is_none() {
            copy.ext.floating_pos_pt = Some((page_index, 72.0, 72.0));
        }
        let required_tiles = (copy.rows as usize).div_ceil(pgx2_table::BNC_TILE_MAX_ROWS);
        if required_tiles > 1 {
            while copy.ext.extra_tile_ids.len() < required_tiles - 1 {
                let extra_id = self.allocate_object_id()?;
                copy.ext.extra_tile_ids.push(extra_id);
            }
        }
        let objs = encode_table_archive_objects(&copy);
        self.upsert_document_objects(objs)?;

        let mut existing_fd_id = None;
        let mut by_page: BTreeMap<u32, Vec<ObjectId>> = BTreeMap::new();
        {
            let doc_objs = self
                .package
                .iwa_components
                .get_mut("Index/Document.iwa")
                .ok_or(ModelError::NotPagesDocument)?
                .ensure_decoded()?;
            if let Some(root) = doc_objs
                .iter()
                .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
            {
                if let Some(rm) = root.primary_message() {
                    existing_fd_id = rm.get_bytes(3).and_then(|b| decode_reference(b).ok());
                }
            }
            if let Some(fid) = existing_fd_id {
                if let Some(fd_obj) = doc_objs.iter().find(|o| o.id == fid) {
                    if let Some(fd_m) = fd_obj.primary_message() {
                        for gb in fd_m.get_all_bytes(1) {
                            let gm = RawMessage::decode(gb)?;
                            let pidx = gm.get_varint(1).unwrap_or(0) as u32;
                            let entry = by_page.entry(pidx).or_default();
                            for rb in gm.get_all_bytes(2) {
                                if let Ok(rid) = decode_reference(rb) {
                                    if !entry.contains(&rid) {
                                        entry.push(rid);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        let fd_id = match existing_fd_id {
            Some(id) => id,
            None => {
                let alloc = self.allocate_object_id()?;
                let doc_objs = self
                    .package
                    .iwa_components
                    .get_mut("Index/Document.iwa")
                    .ok_or(ModelError::NotPagesDocument)?
                    .decode_mut()?;
                if let Some(root) = doc_objs
                    .iter_mut()
                    .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
                {
                    if let Some(rm) = root.primary_message_mut() {
                        rm.set_bytes(3, encode_reference(alloc));
                    }
                }
                alloc
            }
        };
        let list = by_page.entry(page_index).or_default();
        if !list.contains(&copy.table_info_id) {
            list.push(copy.table_info_id);
        }
        let fd_obj = build_floating_drawables_archive(fd_id, &by_page);
        self.upsert_document_objects(vec![fd_obj])
    }

    /// Executes `table_sheet_models` on `PagesDocument`.
    pub fn table_sheet_models(
        &mut self,
        budget: &pgx2_contracts::SecurityBudget,
    ) -> Result<Vec<pgx2_table::TableSheetModel>, ModelError> {
        let tables = self.tables()?;
        let mut out = Vec::with_capacity(tables.len());
        for t in &tables {
            out.push(t.to_sheet_model(budget)?);
        }
        Ok(out)
    }

    /// Executes `upsert_table` on `PagesDocument`.
    pub fn upsert_table(&mut self, table: &PagesTable) -> Result<(), ModelError> {
        let mut copy = table.clone();
        let required_tiles = (copy.rows as usize).div_ceil(pgx2_table::BNC_TILE_MAX_ROWS);
        if required_tiles > 1 {
            while copy.ext.extra_tile_ids.len() < required_tiles - 1 {
                let extra_id = self.allocate_object_id()?;
                copy.ext.extra_tile_ids.push(extra_id);
            }
        }
        let objs = encode_table_archive_objects(&copy);
        self.upsert_document_objects(objs)?;
        let mut snap = self.read_body_snapshot()?;
        let exists = snap
            .attachment_runs
            .iter()
            .any(|r| r.style_id == Some(copy.attachment_id));
        if !exists {
            let total_u16 = snap.text.encode_utf16().count() as u32;
            let anchor = copy.anchor_utf16.min(total_u16);
            snap.attachment_runs.push(StyleRun {
                utf16_index: anchor,
                style_id: Some(copy.attachment_id),
            });
            snap.attachment_runs.sort_by_key(|r| r.utf16_index);
            self.write_body_snapshot(&snap)?;
        }
        Ok(())
    }

    /// Executes `evaluate_all_tables` on `PagesDocument`.
    pub fn evaluate_all_tables(
        &mut self,
        budget: &pgx2_contracts::SecurityBudget,
    ) -> Result<(Vec<PagesTable>, pgx2_calc::RecalcStats), ModelError> {
        let mut tables = self.tables()?;
        if tables.is_empty() {
            return Ok((tables, pgx2_calc::RecalcStats::default()));
        }
        let mut sheet_models = Vec::with_capacity(tables.len());
        for t in &tables {
            sheet_models.push(t.to_sheet_model(budget)?);
        }
        let stats = pgx2_table::evaluate_tables_with_calc_dag(&mut sheet_models, budget)?;
        for (tbl, sh) in tables.iter_mut().zip(&sheet_models) {
            tbl.sync_from_sheet_model(sh);
            self.upsert_table(tbl)?;
        }
        Ok((tables, stats))
    }

    /// Executes `charts` on `PagesDocument`.
    pub fn charts(&mut self) -> Result<Vec<PagesChart>, ModelError> {
        let snap = self.read_body_snapshot()?;
        let _ = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        let mut att_anchors = BTreeMap::new();
        for run in &snap.attachment_runs {
            if let Some(att_id) = run.style_id {
                att_anchors.insert(att_id, run.utf16_index);
            }
        }
        let map = self.decoded_object_map();
        decode_all_charts(&att_anchors, &map)
    }

    /// Executes `upsert_chart` on `PagesDocument`.
    pub fn upsert_chart(&mut self, chart: &PagesChart) -> Result<(), ModelError> {
        let objs = encode_chart_archive_objects(chart);
        self.upsert_document_objects(objs)
    }

    /// Executes `evaluate_all_charts` on `PagesDocument`.
    pub fn evaluate_all_charts(
        &mut self,
        budget: &pgx2_contracts::SecurityBudget,
    ) -> Result<(Vec<PagesChart>, pgx2_calc::RecalcStats), ModelError> {
        let (tables, stats) = self.evaluate_all_tables(budget)?;
        let mut charts = self.charts()?;
        if charts.is_empty() {
            return Ok((charts, stats));
        }
        let mut sheets = Vec::with_capacity(tables.len());
        for tbl in &tables {
            sheets.push(tbl.to_sheet_model(budget)?);
        }
        for ch in &mut charts {
            if ch.spec.has_table_bindings() {
                ch.spec.bind_from_table_sheets(&sheets, budget)?;
                self.upsert_chart(ch)?;
            }
        }
        Ok((charts, stats))
    }

    /// Executes `equations` on `PagesDocument`.
    pub fn equations(&mut self) -> Result<Vec<PagesEquation>, ModelError> {
        let snap = self.read_body_snapshot()?;
        let _ = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        let mut att_anchors = BTreeMap::new();
        for run in &snap.attachment_runs {
            if let Some(att_id) = run.style_id {
                att_anchors.insert(att_id, run.utf16_index);
            }
        }
        let map = self.decoded_object_map();
        decode_all_equations(&att_anchors, &map)
    }

    /// Executes `upsert_equation` on `PagesDocument`.
    pub fn upsert_equation(&mut self, eq: &PagesEquation) -> Result<(), ModelError> {
        let objs = encode_equation_archive_objects(eq);
        self.upsert_document_objects(objs)
    }

    /// Executes `inline_images` on `PagesDocument`.
    pub fn inline_images(&mut self) -> Result<Vec<InlineImage>, ModelError> {
        let snap = self.read_body_snapshot()?;
        let data_names = self.media_data_names()?;
        let _ = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        let map = self.decoded_object_map();
        let mut out = Vec::new();
        for run in &snap.attachment_runs {
            if let Some(att_id) = run.style_id {
                if let Some(img) = decode_inline_image(att_id, run.utf16_index, &map, &data_names)?
                {
                    out.push(img);
                }
            }
        }
        Ok(out)
    }

    /// Executes `footnotes` on `PagesDocument`.
    pub fn footnotes(&mut self) -> Result<Vec<FootnoteEntry>, ModelError> {
        let snap = self.read_body_snapshot()?;
        let _ = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        let map = self.decoded_object_map();
        let mut out = Vec::new();
        let mut num = 1u32;
        for run in &snap.footnote_runs {
            if let Some(att_id) = run.style_id {
                if let Some(att) = map.get(&att_id) {
                    if att.primary_type() == Some(MSG_FOOTNOTE_ATTACHMENT) {
                        let st_id_opt = att.primary_message().and_then(|m| {
                            m.get_bytes(2)
                                .filter(|b| !b.is_empty())
                                .and_then(|b| decode_reference(b).ok())
                                .or_else(|| {
                                    m.get_bytes(1)
                                        .filter(|b| !b.is_empty())
                                        .and_then(|b| decode_reference(b).ok())
                                })
                        });
                        if let Some(st_id) = st_id_opt {
                            if let Some(st_obj) = map.get(&st_id) {
                                let raw_text = st_obj
                                    .primary_message()
                                    .and_then(|m| m.get_str(3).ok().flatten())
                                    .unwrap_or("")
                                    .to_string();
                                let clean = strip_leading_footnote_mark(&raw_text);
                                out.push(FootnoteEntry {
                                    attachment_id: att_id,
                                    storage_id: st_id,
                                    anchor_utf16: run.utf16_index,
                                    number: num,
                                    text: clean,
                                    raw_text,
                                });
                                num += 1;
                            }
                        }
                    }
                }
            }
        }
        Ok(out)
    }

    /// Executes `update_footnote_text` on `PagesDocument`.
    pub fn update_footnote_text(
        &mut self,
        footnote_number: u32,
        new_text: &str,
    ) -> Result<(), ModelError> {
        self.meta_generation = self.meta_generation.wrapping_add(1);
        let fns = self.footnotes()?;
        let entry = fns
            .iter()
            .find(|f| f.number == footnote_number)
            .ok_or(ModelError::MissingFootnoteStorage(footnote_number))?;
        let preserve_mark = entry.raw_text.starts_with('\u{FFFC}');
        let storage_id = entry.storage_id;

        let doc_objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .decode_mut()?;
        let st = doc_objs
            .iter_mut()
            .find(|o| o.id == storage_id && o.primary_type() == Some(MSG_STORAGE))
            .ok_or(ModelError::MissingFootnoteStorage(footnote_number))?;
        let msg = st
            .primary_message_mut()
            .ok_or(ModelError::MissingFootnoteStorage(footnote_number))?;
        let updated = if preserve_mark && !new_text.starts_with('\u{FFFC}') {
            format!("\u{FFFC} {}", new_text)
        } else {
            new_text.to_string()
        };
        msg.set_str(3, &updated);
        Ok(())
    }

    /// Executes `hyperlinks` on `PagesDocument`.
    pub fn hyperlinks(&mut self) -> Result<Vec<HyperlinkSpan>, ModelError> {
        let snap = self.read_body_snapshot()?;
        let total_u16 = snap.text.encode_utf16().count() as u32;
        let _ = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        let map = self.decoded_object_map();
        let mut out = Vec::new();
        for (i, run) in snap.smartfield_runs.iter().enumerate() {
            if let Some(fid) = run.style_id {
                if let Some(fobj) = map.get(&fid) {
                    if fobj.primary_type() == Some(MSG_HYPERLINK_FIELD) {
                        if let Some(m) = fobj.primary_message() {
                            let url = m.get_str(2)?.unwrap_or("").to_string();
                            let next_run_end = snap
                                .smartfield_runs
                                .get(i + 1)
                                .filter(|nr| {
                                    nr.style_id.is_none() && nr.utf16_index > run.utf16_index
                                })
                                .map(|nr| nr.utf16_index);
                            let utf16_end = match next_run_end {
                                Some(end) => end,
                                None => {
                                    let len = m.get_varint(3).unwrap_or(1) as u32;
                                    (run.utf16_index + len).min(total_u16)
                                }
                            };
                            out.push(HyperlinkSpan {
                                attachment_id: fid,
                                utf16_start: run.utf16_index,
                                utf16_end,
                                url,
                            });
                        }
                    }
                }
            }
        }
        Ok(out)
    }

    /// Executes `comments` on `PagesDocument`.
    pub fn comments(&mut self) -> Result<Vec<CommentSpan>, ModelError> {
        let snap = self.read_body_snapshot()?;
        let fns = self.footnotes()?;
        let _ = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        let author_keys: Vec<String> = self
            .package
            .iwa_components
            .keys()
            .filter(|k| k.starts_with("Index/AnnotationAuthorStorage"))
            .cloned()
            .collect();
        for ak in author_keys {
            if let Some(slot) = self.package.iwa_components.get_mut(&ak) {
                let _ = slot.ensure_decoded()?;
            }
        }
        let map = self.decoded_object_map();
        let mut out =
            decode_comments_for_runs(&snap.comment_runs, &snap.text, CommentScope::Body, &map)?;
        if let Some(body_obj) = map.get(&self.body_storage_id) {
            if let Some(bmsg) = body_obj.primary_message() {
                if let Some(att_b) = bmsg.get_bytes(25) {
                    if let Ok(tbl25) = RawMessage::decode(att_b) {
                        for eb in tbl25.get_all_bytes(1) {
                            if let Ok(ent) = RawMessage::decode(eb) {
                                let hid =
                                    match ent.get_bytes(2).and_then(|rb| decode_reference(rb).ok())
                                    {
                                        Some(id) => id,
                                        None => continue,
                                    };
                                if out.iter().any(|c| c.highlight_id == hid) {
                                    continue;
                                }
                                let (st, ln) = ent
                                    .get_bytes(1)
                                    .and_then(|rb| RawMessage::decode(rb).ok())
                                    .map(|rm| {
                                        (
                                            rm.get_varint(1).unwrap_or(0) as u32,
                                            rm.get_varint(2).unwrap_or(0) as u32,
                                        )
                                    })
                                    .unwrap_or_else(|| (ent.get_varint(1).unwrap_or(0) as u32, 0));
                                let pair = [
                                    StyleRun {
                                        utf16_index: st,
                                        style_id: Some(hid),
                                    },
                                    StyleRun {
                                        utf16_index: st + ln,
                                        style_id: None,
                                    },
                                ];
                                let mut extra = decode_comments_for_runs(
                                    &pair,
                                    &snap.text,
                                    CommentScope::Body,
                                    &map,
                                )?;
                                out.append(&mut extra);
                            }
                        }
                    }
                }
            }
        }

        for fn_ent in &fns {
            if let Some(st_obj) = map.get(&fn_ent.storage_id) {
                if let Some(st_msg) = st_obj.primary_message() {
                    if let Some(cb) = st_msg.get_bytes(23) {
                        let fn_runs = decode_object_attribute_table(cb)?;
                        let mut fn_comments = decode_comments_for_runs(
                            &fn_runs,
                            &fn_ent.raw_text,
                            CommentScope::Footnote {
                                footnote_number: fn_ent.number,
                            },
                            &map,
                        )?;
                        out.append(&mut fn_comments);
                    }
                }
            }
        }
        Ok(out)
    }

    /// Executes `tracked_changes` on `PagesDocument`.
    pub fn tracked_changes(&mut self) -> Result<Vec<TrackedChangeSpan>, ModelError> {
        let snap = self.read_body_snapshot()?;
        let _ = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        let map = self.decoded_object_map();
        let mut out = decode_tracked_changes(
            &snap.insertion_runs,
            &snap.text,
            TrackedChangeKind::Insertion,
            &map,
        );
        out.extend(decode_tracked_changes(
            &snap.deletion_runs,
            &snap.text,
            TrackedChangeKind::Deletion,
            &map,
        ));
        out.sort_by_key(|c| c.utf16_start);
        Ok(out)
    }
}
