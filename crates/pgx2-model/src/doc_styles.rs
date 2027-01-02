#![forbid(unsafe_code)]

//! `PagesDocument` stylesheet resolution, sections, floating shapes, and style builders.

use crate::*;
use pgx2_container::{ComponentSlot, PagesPackage};
use pgx2_contracts::SecurityBudget;
use pgx2_wire::{decode_reference, encode_reference, ArchiveObject, ObjectId, RawMessage};
use std::collections::{BTreeMap, BTreeSet};

/// Maps desktop-only font families absent on iOS builds to the platform substitute family.
/// Returns `true` when a substitution occurred.
fn normalize_ios_unavailable_font(family: &mut String) -> bool {
    match family.as_str() {
        "LucidaGrande" | "Lucida Grande" => {
            family.clear();
            family.push_str("Helvetica");
            true
        }
        "LucidaGrande-Bold" | "Lucida Grande Bold" => {
            family.clear();
            family.push_str("Helvetica-Bold");
            true
        }
        _ => false,
    }
}

/// Extracts a solid `RgbaColor` from a `TSD.FillArchive` sub-message (`f46`), where field `1`
/// carries the embedded `TSP.Color` payload.
fn decode_tsd_fill_color(props: &RawMessage) -> Option<RgbaColor> {
    let fill_bytes = props.get_bytes(46)?;
    if fill_bytes.is_empty() {
        return None;
    }
    let fill_msg = RawMessage::decode(fill_bytes).ok()?;
    let color_bytes = fill_msg.get_bytes(1)?;
    if color_bytes.is_empty() {
        return None;
    }
    RgbaColor::from_tsp_color_bytes(color_bytes).ok()
}

/// Decodes `TSWP.ListStyleArchive` field `11` (`label_types`: `0=None, 1=Image, 2=String,
/// 3=Number`) across both unpacked varints and packed length-delimited varint fields.
fn decode_list_label_types(msg: &RawMessage) -> Vec<u64> {
    let mut out = Vec::new();
    for f in &msg.fields {
        if f.field_number != 11 {
            continue;
        }
        match &f.value {
            pgx2_wire::FieldValue::Varint(v) => {
                if out.len() < 32 {
                    out.push(*v);
                }
            }
            pgx2_wire::FieldValue::LengthDelimited(bytes) => {
                let mut idx = 0usize;
                while idx < bytes.len() && out.len() < 32 {
                    let mut val = 0u64;
                    let mut shift = 0u32;
                    while idx < bytes.len() && shift < 64 {
                        let b = bytes[idx];
                        idx += 1;
                        val |= ((b & 0x7F) as u64) << shift;
                        if (b & 0x80) == 0 {
                            break;
                        }
                        shift += 7;
                    }
                    out.push(val);
                }
            }
            _ => {}
        }
    }
    out
}

impl PagesDocument {
    pub fn character_styles(
        &mut self,
    ) -> Result<BTreeMap<ObjectId, CharacterStyleSummary>, ModelError> {
        let mut raw = BTreeMap::new();
        let mut parents: BTreeMap<ObjectId, ObjectId> = BTreeMap::new();
        let mut explicit_ul: BTreeMap<ObjectId, bool> = BTreeMap::new();
        let mut explicit_st: BTreeMap<ObjectId, bool> = BTreeMap::new();
        let mut explicit_sup: BTreeMap<ObjectId, bool> = BTreeMap::new();
        let mut clear_color: BTreeMap<ObjectId, bool> = BTreeMap::new();
        let mut clear_bg: BTreeMap<ObjectId, bool> = BTreeMap::new();
        let mut clear_font: BTreeMap<ObjectId, bool> = BTreeMap::new();
        let scan_comps = self.style_scan_component_keys()?;
        for comp in scan_comps {
            if let Some(slot) = self.package.iwa_components.get_mut(&comp) {
                for o in slot.ensure_decoded()? {
                    if let Some(mut cs) = decode_character_style(o)? {
                        if raw.contains_key(&cs.id) {
                            continue;
                        }
                        if let Some(msg) = o.primary_message() {
                            if let Some(pid) = msg
                                .get_bytes(1)
                                .and_then(|b| RawMessage::decode(b).ok())
                                .and_then(|sup| sup.get_bytes(3).map(|x| x.to_vec()))
                                .and_then(|pb| decode_reference(&pb).ok())
                            {
                                parents.insert(cs.id, pid);
                            }
                            if let Some(props) =
                                msg.get_bytes(11).and_then(|b| RawMessage::decode(b).ok())
                            {
                                if cs.color.is_none() {
                                    cs.color = decode_tsd_fill_color(&props);
                                }
                                if props.get_varint(11).is_some() {
                                    explicit_ul.insert(cs.id, true);
                                }
                                if props.get_varint(12).is_some() {
                                    explicit_st.insert(cs.id, true);
                                }
                                if props.get_varint(10).is_some() {
                                    explicit_sup.insert(cs.id, true);
                                }
                                if props.get_bool(6) == Some(true) && cs.color.is_none() {
                                    clear_color.insert(cs.id, true);
                                }
                                if props.get_bool(25) == Some(true) && cs.background_color.is_none()
                                {
                                    clear_bg.insert(cs.id, true);
                                }
                                if props.get_bool(4) == Some(true) && cs.font_family.is_none() {
                                    clear_font.insert(cs.id, true);
                                }
                            }
                        }
                        raw.insert(cs.id, cs);
                    }
                }
            }
        }
        let max_hops = SecurityBudget::strict_default().max_idref_hops();
        let ios_touch_build = self.is_ios_touch_build();
        let mut out = BTreeMap::new();
        for (&id, base) in &raw {
            let mut merged = base.clone();
            let mut has_ul = *explicit_ul.get(&id).unwrap_or(&false);
            let mut has_st = *explicit_st.get(&id).unwrap_or(&false);
            let mut has_sup = *explicit_sup.get(&id).unwrap_or(&false);
            let mut stop_color = *clear_color.get(&id).unwrap_or(&false);
            let mut stop_bg = *clear_bg.get(&id).unwrap_or(&false);
            let mut stop_font = *clear_font.get(&id).unwrap_or(&false);
            let mut cur = parents.get(&id).copied();
            let mut hops = 0usize;
            let mut visited = BTreeSet::new();
            visited.insert(id);
            while let Some(pid) = cur {
                if hops >= max_hops || !visited.insert(pid) {
                    break;
                }
                if let Some(p) = raw.get(&pid) {
                    if merged.bold_explicit.is_none() {
                        if let Some(pb) = p.bold_explicit {
                            merged.bold_explicit = Some(pb);
                            merged.bold = pb;
                        } else if p.bold {
                            merged.bold = true;
                        }
                    }
                    if merged.italic_explicit.is_none() {
                        if let Some(pi) = p.italic_explicit {
                            merged.italic_explicit = Some(pi);
                            merged.italic = pi;
                        } else if p.italic {
                            merged.italic = true;
                        }
                    }
                    if !has_ul && !merged.underline && p.underline {
                        merged.underline = true;
                        has_ul = true;
                    } else if !has_ul && *explicit_ul.get(&pid).unwrap_or(&false) {
                        has_ul = true;
                    }
                    if !has_st && !merged.strikethru && p.strikethru {
                        merged.strikethru = true;
                        has_st = true;
                    } else if !has_st && *explicit_st.get(&pid).unwrap_or(&false) {
                        has_st = true;
                    }
                    if !has_sup && !merged.superscript && !merged.subscript {
                        merged.superscript = p.superscript;
                        merged.subscript = p.subscript;
                        if p.superscript || p.subscript || *explicit_sup.get(&pid).unwrap_or(&false)
                        {
                            has_sup = true;
                        }
                    }
                    if !merged.monospace && p.monospace {
                        merged.monospace = true;
                    }
                    if merged.font_size_pt.is_none() {
                        merged.font_size_pt = p.font_size_pt;
                    }
                    if !stop_font && merged.font_family.is_none() {
                        if p.font_family.is_some() {
                            merged.font_family = p.font_family.clone();
                        } else if *clear_font.get(&pid).unwrap_or(&false) {
                            stop_font = true;
                        }
                    }
                    if !stop_color && merged.color.is_none() {
                        if p.color.is_some() {
                            merged.color = p.color;
                        } else if *clear_color.get(&pid).unwrap_or(&false) {
                            stop_color = true;
                        }
                    }
                    if !stop_bg && merged.background_color.is_none() {
                        if p.background_color.is_some() {
                            merged.background_color = p.background_color;
                        } else if *clear_bg.get(&pid).unwrap_or(&false) {
                            stop_bg = true;
                        }
                    }
                }
                cur = parents.get(&pid).copied();
                hops += 1;
            }
            if ios_touch_build {
                if let Some(fam) = merged.font_family.as_mut() {
                    normalize_ios_unavailable_font(fam);
                }
            }
            out.insert(id, merged);
        }
        Ok(out)
    }

    pub fn list_styles(&mut self) -> Result<BTreeMap<ObjectId, ListKind>, ModelError> {
        let mut raw_kind: BTreeMap<ObjectId, Option<ListKind>> = BTreeMap::new();
        let mut parents: BTreeMap<ObjectId, ObjectId> = BTreeMap::new();
        let mut all_ids: Vec<ObjectId> = Vec::new();
        let scan_comps = self.style_scan_component_keys()?;
        for comp in scan_comps {
            if let Some(slot) = self.package.iwa_components.get_mut(&comp) {
                for o in slot.ensure_decoded()? {
                    if o.primary_type() != Some(MSG_LIST_STYLE) || raw_kind.contains_key(&o.id) {
                        continue;
                    }
                    all_ids.push(o.id);
                    if let Some(msg) = o.primary_message() {
                        if let Some(sup_b) = msg.get_bytes(1) {
                            if let Ok(sup) = RawMessage::decode(sup_b) {
                                if let Some(pb) = sup.get_bytes(3) {
                                    if let Ok(pid) = decode_reference(pb) {
                                        parents.insert(o.id, pid);
                                    }
                                }
                            }
                        }
                        let label_types = decode_list_label_types(msg);
                        if !label_types.is_empty() {
                            let kind_from_f11 = if label_types.contains(&3) {
                                ListKind::Numbered
                            } else if label_types.contains(&1) || label_types.contains(&2) {
                                ListKind::Bullet
                            } else {
                                ListKind::None
                            };
                            raw_kind.insert(o.id, Some(kind_from_f11));
                            continue;
                        }
                        let has_explicit_name = msg
                            .get_bytes(1)
                            .and_then(|b| RawMessage::decode(b).ok())
                            .map(|sup| {
                                !sup.get_str(1).ok().flatten().unwrap_or("").is_empty()
                                    || !sup.get_str(2).ok().flatten().unwrap_or("").is_empty()
                            })
                            .unwrap_or(false);
                        let has_explicit_num_or_bullet = msg
                            .fields
                            .iter()
                            .any(|f| f.field_number == 15 || f.field_number == 16);
                        if has_explicit_name || has_explicit_num_or_bullet {
                            if let Some(k) = decode_list_style_kind(o)? {
                                raw_kind.insert(o.id, Some(k));
                            }
                        } else {
                            raw_kind.entry(o.id).or_insert(None);
                        }
                    }
                }
            }
        }
        let max_hops = SecurityBudget::strict_default().max_idref_hops();
        let mut out = BTreeMap::new();
        for id in all_ids {
            let mut resolved = raw_kind.get(&id).copied().flatten();
            let mut cur = parents.get(&id).copied();
            let mut hops = 0usize;
            let mut visited = BTreeSet::new();
            visited.insert(id);
            while resolved.is_none() && hops < max_hops {
                let Some(pid) = cur else {
                    break;
                };
                if !visited.insert(pid) {
                    break;
                }
                if let Some(Some(pk)) = raw_kind.get(&pid) {
                    resolved = Some(*pk);
                    break;
                }
                cur = parents.get(&pid).copied();
                hops += 1;
            }
            out.insert(id, resolved.unwrap_or(ListKind::None));
        }
        Ok(out)
    }

    #[doc(hidden)]
    pub fn list_style_metrics(
        &mut self,
    ) -> Result<BTreeMap<ObjectId, ListStyleMetrics>, ModelError> {
        let kinds = self.list_styles()?;
        let mut raw_label: BTreeMap<ObjectId, Vec<f32>> = BTreeMap::new();
        let mut raw_text: BTreeMap<ObjectId, Vec<f32>> = BTreeMap::new();
        let mut parents: BTreeMap<ObjectId, ObjectId> = BTreeMap::new();
        let mut seen_list_ids = BTreeSet::new();
        let scan_comps = self.style_scan_component_keys()?;
        for comp in scan_comps {
            if let Some(slot) = self.package.iwa_components.get_mut(&comp) {
                for o in slot.ensure_decoded()? {
                    if o.primary_type() != Some(MSG_LIST_STYLE) || !seen_list_ids.insert(o.id) {
                        continue;
                    }
                    if let Some(msg) = o.primary_message() {
                        if let Some(sup_b) = msg.get_bytes(1) {
                            if let Ok(sup) = RawMessage::decode(sup_b) {
                                if let Some(pb) = sup.get_bytes(3) {
                                    if let Ok(pid) = decode_reference(pb) {
                                        parents.insert(o.id, pid);
                                    }
                                }
                            }
                        }
                        let mut f12 = Vec::new();
                        let mut f13 = Vec::new();
                        for f in &msg.fields {
                            let target = match f.field_number {
                                12 => Some(&mut f12),
                                13 => Some(&mut f13),
                                _ => None,
                            };
                            if let Some(dst) = target {
                                match &f.value {
                                    pgx2_wire::FieldValue::Fixed32(bytes) => {
                                        let v = f32::from_le_bytes(*bytes);
                                        if v.is_finite() {
                                            dst.push(v);
                                        }
                                    }
                                    pgx2_wire::FieldValue::LengthDelimited(packed) => {
                                        for ch in packed.as_chunks::<4>().0 {
                                            let v = f32::from_le_bytes(*ch);
                                            if v.is_finite() {
                                                dst.push(v);
                                            }
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                        if !f12.is_empty() {
                            raw_text.insert(o.id, f12);
                        }
                        if !f13.is_empty() {
                            raw_label.insert(o.id, f13);
                        }
                    }
                }
            }
        }
        let max_hops = SecurityBudget::strict_default().max_idref_hops();
        let mut out = BTreeMap::new();
        for (id, kind) in kinds {
            let mut label_indents_pt = raw_label.get(&id).cloned().unwrap_or_default();
            let mut text_indents_em = raw_text.get(&id).cloned().unwrap_or_default();
            let mut cur = parents.get(&id).copied();
            let mut hops = 0usize;
            let mut visited = BTreeSet::new();
            visited.insert(id);
            while (label_indents_pt.is_empty() || text_indents_em.is_empty()) && hops < max_hops {
                let Some(pid) = cur else {
                    break;
                };
                if !visited.insert(pid) {
                    break;
                }
                if label_indents_pt.is_empty() {
                    if let Some(v) = raw_label.get(&pid) {
                        label_indents_pt = v.clone();
                    }
                }
                if text_indents_em.is_empty() {
                    if let Some(v) = raw_text.get(&pid) {
                        text_indents_em = v.clone();
                    }
                }
                cur = parents.get(&pid).copied();
                hops += 1;
            }
            out.insert(
                id,
                ListStyleMetrics {
                    kind,
                    label_indents_pt,
                    text_indents_em,
                },
            );
        }
        Ok(out)
    }

    /// Decodes per-level list formatting (`f15` number types, `f16` custom bullet strings,
    /// `f25` tiered flags) with parent inheritance for `TSWP.ListStyleArchive` (`2023`).
    #[doc(hidden)]
    #[allow(clippy::type_complexity)]
    pub fn list_style_level_specs(
        &mut self,
    ) -> Result<BTreeMap<ObjectId, (Vec<u32>, Vec<String>, Vec<bool>)>, ModelError> {
        let mut raw_num: BTreeMap<ObjectId, Vec<u32>> = BTreeMap::new();
        let mut raw_str: BTreeMap<ObjectId, Vec<String>> = BTreeMap::new();
        let mut raw_tiered: BTreeMap<ObjectId, Vec<bool>> = BTreeMap::new();
        let mut parents: BTreeMap<ObjectId, ObjectId> = BTreeMap::new();
        let mut all_ids = Vec::new();
        let mut seen_list_specs = BTreeSet::new();
        let scan_comps = self.style_scan_component_keys()?;
        for comp in scan_comps {
            if let Some(slot) = self.package.iwa_components.get_mut(&comp) {
                for o in slot.ensure_decoded()? {
                    if o.primary_type() != Some(MSG_LIST_STYLE) || !seen_list_specs.insert(o.id) {
                        continue;
                    }
                    all_ids.push(o.id);
                    if let Some(msg) = o.primary_message() {
                        if let Some(sup_b) = msg.get_bytes(1) {
                            if let Ok(sup) = RawMessage::decode(sup_b) {
                                if let Some(pb) = sup.get_bytes(3) {
                                    if let Ok(pid) = decode_reference(pb) {
                                        parents.insert(o.id, pid);
                                    }
                                }
                            }
                        }
                        let mut f15 = Vec::new();
                        let mut f16 = Vec::new();
                        let mut f25 = Vec::new();
                        for f in &msg.fields {
                            match f.field_number {
                                15 => match &f.value {
                                    pgx2_wire::FieldValue::Varint(v) if f15.len() < 16 => {
                                        f15.push(*v as u32);
                                    }
                                    pgx2_wire::FieldValue::LengthDelimited(bytes) => {
                                        let mut idx = 0usize;
                                        while idx < bytes.len() && f15.len() < 16 {
                                            let mut val = 0u64;
                                            let mut shift = 0u32;
                                            while idx < bytes.len() && shift < 64 {
                                                let b = bytes[idx];
                                                idx += 1;
                                                val |= ((b & 0x7F) as u64) << shift;
                                                if (b & 0x80) == 0 {
                                                    break;
                                                }
                                                shift += 7;
                                            }
                                            f15.push(val as u32);
                                        }
                                    }
                                    _ => {}
                                },
                                16 => {
                                    if let pgx2_wire::FieldValue::LengthDelimited(bytes) = &f.value
                                    {
                                        if f16.len() < 16 {
                                            if let Ok(s) = std::str::from_utf8(bytes) {
                                                f16.push(s.to_string());
                                            }
                                        }
                                    }
                                }
                                25 => match &f.value {
                                    pgx2_wire::FieldValue::Varint(v) if f25.len() < 16 => {
                                        f25.push(*v != 0);
                                    }
                                    pgx2_wire::FieldValue::LengthDelimited(bytes) => {
                                        for &b in bytes.iter().take(16) {
                                            f25.push(b != 0);
                                        }
                                    }
                                    _ => {}
                                },
                                _ => {}
                            }
                        }
                        if !f15.is_empty() {
                            raw_num.insert(o.id, f15);
                        }
                        if !f16.is_empty() {
                            raw_str.insert(o.id, f16);
                        }
                        if !f25.is_empty() {
                            raw_tiered.insert(o.id, f25);
                        }
                    }
                }
            }
        }
        let max_hops = SecurityBudget::strict_default().max_idref_hops();
        let mut out = BTreeMap::new();
        for id in all_ids {
            let mut n = raw_num.get(&id).cloned().unwrap_or_default();
            let mut s = raw_str.get(&id).cloned().unwrap_or_default();
            let mut t = raw_tiered.get(&id).cloned().unwrap_or_default();
            let mut cur = parents.get(&id).copied();
            let mut hops = 0usize;
            let mut visited = BTreeSet::new();
            visited.insert(id);
            while (n.is_empty() || s.is_empty() || t.is_empty()) && hops < max_hops {
                let Some(pid) = cur else {
                    break;
                };
                if !visited.insert(pid) {
                    break;
                }
                if n.is_empty() {
                    if let Some(v) = raw_num.get(&pid) {
                        n = v.clone();
                    }
                }
                if s.is_empty() {
                    if let Some(v) = raw_str.get(&pid) {
                        s = v.clone();
                    }
                }
                if t.is_empty() {
                    if let Some(v) = raw_tiered.get(&pid) {
                        t = v.clone();
                    }
                }
                cur = parents.get(&pid).copied();
                hops += 1;
            }
            if !n.is_empty() || !s.is_empty() || !t.is_empty() {
                out.insert(id, (n, s, t));
            }
        }
        Ok(out)
    }

    pub fn paragraph_styles(&mut self) -> Result<Vec<ParagraphStyleSummary>, ModelError> {
        let mut styles = Vec::new();
        let mut raw_font_opt: BTreeMap<ObjectId, Option<f32>> = BTreeMap::new();
        let mut raw_bold_opt: BTreeMap<ObjectId, Option<bool>> = BTreeMap::new();
        let mut raw_italic_opt: BTreeMap<ObjectId, Option<bool>> = BTreeMap::new();
        let mut raw_family_opt: BTreeMap<ObjectId, Option<String>> = BTreeMap::new();
        let mut raw_color_opt: BTreeMap<ObjectId, Option<RgbaColor>> = BTreeMap::new();
        let mut raw_bg_opt: BTreeMap<ObjectId, Option<RgbaColor>> = BTreeMap::new();
        let mut raw_align_opt: BTreeMap<ObjectId, Option<TextAlignment>> = BTreeMap::new();
        let mut raw_before_opt: BTreeMap<ObjectId, Option<f32>> = BTreeMap::new();
        let mut raw_after_opt: BTreeMap<ObjectId, Option<f32>> = BTreeMap::new();
        let mut raw_left_indent_opt: BTreeMap<ObjectId, Option<f32>> = BTreeMap::new();
        let mut raw_first_indent_opt: BTreeMap<ObjectId, Option<f32>> = BTreeMap::new();
        let mut raw_linespace_opt: BTreeMap<ObjectId, Option<f32>> = BTreeMap::new();
        let mut raw_border_opt: BTreeMap<ObjectId, Option<ParaBorderSpec>> = BTreeMap::new();
        let mut raw_keep_next_opt: BTreeMap<ObjectId, Option<bool>> = BTreeMap::new();
        let mut raw_page_break_opt: BTreeMap<ObjectId, Option<bool>> = BTreeMap::new();
        let mut raw_callout_opt: BTreeMap<ObjectId, Option<bool>> = BTreeMap::new();
        let mut raw_clear_color: BTreeMap<ObjectId, bool> = BTreeMap::new();
        let mut raw_clear_bg: BTreeMap<ObjectId, bool> = BTreeMap::new();
        let mut raw_clear_family: BTreeMap<ObjectId, bool> = BTreeMap::new();
        let mut raw_clear_ls: BTreeMap<ObjectId, bool> = BTreeMap::new();
        let mut raw_clear_border: BTreeMap<ObjectId, bool> = BTreeMap::new();

        let scan_comps = self.style_scan_component_keys()?;
        for comp in scan_comps {
            let slot = match self.package.iwa_components.get_mut(&comp) {
                Some(s) => s,
                None => continue,
            };
            let objs = slot.ensure_decoded()?;
            for obj in objs
                .iter()
                .filter(|o| o.primary_type() == Some(MSG_PARA_STYLE))
            {
                if styles
                    .iter()
                    .any(|s: &ParagraphStyleSummary| s.id == obj.id)
                {
                    continue;
                }
                if let Some(msg) = obj.primary_message() {
                    let super_msg = match msg.get_bytes(1) {
                        Some(b) => RawMessage::decode(b)?,
                        None => RawMessage::default(),
                    };
                    let props_msg = match msg.get_bytes(12) {
                        Some(b) => RawMessage::decode(b)?,
                        None => RawMessage::default(),
                    };
                    let char_msg = match msg.get_bytes(11) {
                        Some(b) => RawMessage::decode(b)?,
                        None => RawMessage::default(),
                    };
                    let parent = match super_msg.get_bytes(3) {
                        Some(b) => Some(decode_reference(b)?),
                        None => None,
                    };
                    let name = super_msg.get_str(1)?.unwrap_or("").to_string();
                    let identifier = super_msg.get_str(2)?.unwrap_or("").to_string();
                    let has_fill_bytes = props_msg.get_bytes(6).is_some_and(|b| !b.is_empty());
                    let clear_fill_flag = props_msg.get_bool(5) == Some(true) && !has_fill_bytes;
                    let callout_opt = if identifier.contains("callout") || has_fill_bytes {
                        Some(true)
                    } else if clear_fill_flag {
                        Some(false)
                    } else {
                        None
                    };
                    let is_callout = callout_opt.unwrap_or(false);
                    let keep_next_opt = props_msg.get_varint(10).map(|v| v != 0);
                    let page_break_opt = props_msg.get_varint(14).map(|v| v != 0);

                    let outline_raw = props_msg.get_varint(27);
                    let heading_level = match outline_raw {
                        Some(v) if v < 6 => Some((v as u8) + 1),
                        _ => None,
                    };

                    let font_opt = char_msg.get_f32(3);
                    let font_name = char_msg.get_str(5)?.unwrap_or("");
                    let family_opt = if font_name.is_empty() {
                        None
                    } else {
                        Some(font_name.to_string())
                    };
                    let bold_opt = char_msg.get_bool(1).or_else(|| {
                        if font_name.contains("Bold") {
                            Some(true)
                        } else {
                            None
                        }
                    });
                    let italic_opt = char_msg.get_bool(2).or_else(|| {
                        if font_name.contains("Italic") || font_name.contains("Oblique") {
                            Some(true)
                        } else {
                            None
                        }
                    });
                    let color_opt = match char_msg.get_bytes(7) {
                        Some(b) if !b.is_empty() => RgbaColor::from_tsp_color_bytes(b).ok(),
                        _ => None,
                    }
                    .or_else(|| decode_tsd_fill_color(&char_msg));
                    let bg_opt = match char_msg.get_bytes(26) {
                        Some(b) if !b.is_empty() => RgbaColor::from_tsp_color_bytes(b).ok(),
                        _ => None,
                    };
                    let clear_color_flag =
                        char_msg.get_bool(6) == Some(true) && color_opt.is_none();
                    let clear_bg_flag = char_msg.get_bool(25) == Some(true) && bg_opt.is_none();
                    let clear_family_flag =
                        char_msg.get_bool(4) == Some(true) && family_opt.is_none();
                    let align_opt = props_msg.get_varint(1).map(TextAlignment::from_u64);
                    let first_indent_opt = props_msg.get_f32(7);
                    let left_indent_opt = props_msg.get_f32(11);
                    let after_opt = props_msg.get_f32(20);
                    let before_opt = props_msg.get_f32(21);

                    let clear_ls_flag = props_msg.get_bool(12) == Some(true);
                    let linespace_opt = props_msg
                        .get_bytes(13)
                        .and_then(|b| RawMessage::decode(b).ok())
                        .and_then(|ls| {
                            let mode = ls.get_varint(1).unwrap_or(0);
                            let amt = ls.get_f32(2).unwrap_or(0.0);
                            if mode == 0 {
                                if amt > 0.25 && amt < 6.0 {
                                    Some(amt)
                                } else {
                                    Some(1.0)
                                }
                            } else {
                                None
                            }
                        });
                    let clear_border_flag =
                        props_msg.get_bool(31) == Some(true) || props_msg.get_varint(15) == Some(0);

                    let border_sides_opt = props_msg.get_varint(15).map(|v| (v & 0x0F) as u8);
                    let border_offset = props_msg
                        .get_bytes(17)
                        .and_then(|b| RawMessage::decode(b).ok())
                        .and_then(|ro| ro.get_f32(2).or_else(|| ro.get_f32(1)))
                        .unwrap_or(0.0);
                    let (border_width_pt, border_color) = props_msg
                        .get_bytes(32)
                        .and_then(|b| RawMessage::decode(b).ok())
                        .map(|st| {
                            let col = st
                                .get_bytes(1)
                                .filter(|cb| !cb.is_empty())
                                .and_then(|cb| RgbaColor::from_tsp_color_bytes(cb).ok());
                            let w = st.get_f32(2).unwrap_or(0.5);
                            (w, col)
                        })
                        .unwrap_or((0.5, None));
                    let border_opt = border_sides_opt
                        .filter(|&sides| sides != 0)
                        .map(|sides| (sides, border_width_pt, border_color, border_offset));

                    raw_font_opt.insert(obj.id, font_opt);
                    raw_bold_opt.insert(obj.id, bold_opt);
                    raw_italic_opt.insert(obj.id, italic_opt);
                    raw_family_opt.insert(obj.id, family_opt.clone());
                    raw_color_opt.insert(obj.id, color_opt);
                    raw_bg_opt.insert(obj.id, bg_opt);
                    raw_align_opt.insert(obj.id, align_opt);
                    raw_before_opt.insert(obj.id, before_opt);
                    raw_after_opt.insert(obj.id, after_opt);
                    raw_left_indent_opt.insert(obj.id, left_indent_opt);
                    raw_first_indent_opt.insert(obj.id, first_indent_opt);
                    raw_linespace_opt.insert(obj.id, linespace_opt);
                    raw_border_opt.insert(obj.id, border_opt);
                    raw_keep_next_opt.insert(obj.id, keep_next_opt);
                    raw_page_break_opt.insert(obj.id, page_break_opt);
                    raw_callout_opt.insert(obj.id, callout_opt);
                    raw_clear_color.insert(obj.id, clear_color_flag);
                    raw_clear_bg.insert(obj.id, clear_bg_flag);
                    raw_clear_family.insert(obj.id, clear_family_flag);
                    raw_clear_ls.insert(obj.id, clear_ls_flag && linespace_opt.is_none());
                    raw_clear_border.insert(obj.id, clear_border_flag && border_opt.is_none());

                    let (b_sides, b_w, b_col, b_off) = border_opt.unwrap_or((0, 0.5, None, 0.0));
                    styles.push(ParagraphStyleSummary {
                        id: obj.id,
                        name,
                        identifier,
                        parent,
                        is_variation: super_msg.get_varint(4).unwrap_or(0) != 0,
                        alignment: align_opt.unwrap_or(TextAlignment::Left),
                        keep_with_next: keep_next_opt.unwrap_or(false),
                        page_break_before: page_break_opt.unwrap_or(false),
                        is_callout,
                        heading_level,
                        first_line_indent_pt: first_indent_opt.unwrap_or(0.0),
                        left_indent_pt: left_indent_opt.unwrap_or(0.0),
                        space_before_pt: before_opt.unwrap_or(0.0),
                        space_after_pt: after_opt.unwrap_or(0.0),
                        font_size_pt: font_opt.unwrap_or(11.0),
                        bold_heading: bold_opt.unwrap_or(false),
                        italic: italic_opt.unwrap_or(false),
                        font_family: family_opt.unwrap_or_default(),
                        text_color: color_opt,
                        background_color: bg_opt,
                        line_spacing_multiple: linespace_opt,
                        border_sides: b_sides,
                        border_width_pt: b_w,
                        border_color: b_col,
                        border_offset_pt: b_off,
                    });
                }
            }
        }

        let max_hops = SecurityBudget::strict_default().max_idref_hops();
        let snapshot_styles = styles.clone();
        for s in &mut styles {
            let mut cur = s.parent;
            let mut hops = 0usize;
            let mut visited = BTreeSet::new();
            visited.insert(s.id);
            let mut has_font = raw_font_opt.get(&s.id).copied().flatten().is_some();
            let mut has_bold = raw_bold_opt.get(&s.id).copied().flatten().is_some();
            let mut has_italic = raw_italic_opt.get(&s.id).copied().flatten().is_some();
            let mut has_family = raw_family_opt.get(&s.id).and_then(|x| x.as_ref()).is_some()
                || *raw_clear_family.get(&s.id).unwrap_or(&false);
            let mut has_color = raw_color_opt.get(&s.id).copied().flatten().is_some()
                || *raw_clear_color.get(&s.id).unwrap_or(&false);
            let mut has_bg = raw_bg_opt.get(&s.id).copied().flatten().is_some()
                || *raw_clear_bg.get(&s.id).unwrap_or(&false);
            let mut has_align = raw_align_opt.get(&s.id).copied().flatten().is_some();
            let mut has_before = raw_before_opt.get(&s.id).copied().flatten().is_some();
            let mut has_after = raw_after_opt.get(&s.id).copied().flatten().is_some();
            let mut has_left_ind = raw_left_indent_opt.get(&s.id).copied().flatten().is_some();
            let mut has_first_ind = raw_first_indent_opt.get(&s.id).copied().flatten().is_some();
            let mut has_ls = raw_linespace_opt.get(&s.id).copied().flatten().is_some()
                || *raw_clear_ls.get(&s.id).unwrap_or(&false);
            let mut has_border = raw_border_opt.get(&s.id).copied().flatten().is_some()
                || *raw_clear_border.get(&s.id).unwrap_or(&false);
            let mut has_keep_next = raw_keep_next_opt.get(&s.id).copied().flatten().is_some();
            let mut has_page_break = raw_page_break_opt.get(&s.id).copied().flatten().is_some();
            let mut has_callout = raw_callout_opt.get(&s.id).copied().flatten().is_some();

            while let Some(pid) = cur {
                if !visited.insert(pid) || hops >= max_hops {
                    return Err(ModelError::CyclicStyleInheritance(s.id));
                }
                if let Some(p_style) = snapshot_styles.iter().find(|x| x.id == pid) {
                    if !has_font {
                        if let Some(pf) = raw_font_opt.get(&pid).copied().flatten() {
                            s.font_size_pt = pf;
                            has_font = true;
                        }
                    }
                    if !has_bold {
                        if let Some(pb) = raw_bold_opt.get(&pid).copied().flatten() {
                            s.bold_heading = pb;
                            has_bold = true;
                        }
                    }
                    if !has_italic {
                        if let Some(pi) = raw_italic_opt.get(&pid).copied().flatten() {
                            s.italic = pi;
                            has_italic = true;
                        }
                    }
                    if !has_family {
                        if let Some(pfam) = raw_family_opt.get(&pid).and_then(|x| x.as_ref()) {
                            s.font_family = pfam.clone();
                            has_family = true;
                        } else if *raw_clear_family.get(&pid).unwrap_or(&false) {
                            has_family = true;
                        }
                    }
                    if !has_color {
                        if let Some(pc) = raw_color_opt.get(&pid).copied().flatten() {
                            s.text_color = Some(pc);
                            has_color = true;
                        } else if *raw_clear_color.get(&pid).unwrap_or(&false) {
                            has_color = true;
                        }
                    }
                    if !has_bg {
                        if let Some(pbg) = raw_bg_opt.get(&pid).copied().flatten() {
                            s.background_color = Some(pbg);
                            has_bg = true;
                        } else if *raw_clear_bg.get(&pid).unwrap_or(&false) {
                            has_bg = true;
                        }
                    }
                    if !has_align {
                        if let Some(pa) = raw_align_opt.get(&pid).copied().flatten() {
                            s.alignment = pa;
                            has_align = true;
                        }
                    }
                    if !has_before {
                        if let Some(pb) = raw_before_opt.get(&pid).copied().flatten() {
                            s.space_before_pt = pb;
                            has_before = true;
                        }
                    }
                    if !has_after {
                        if let Some(pa) = raw_after_opt.get(&pid).copied().flatten() {
                            s.space_after_pt = pa;
                            has_after = true;
                        }
                    }
                    if !has_left_ind {
                        if let Some(pl) = raw_left_indent_opt.get(&pid).copied().flatten() {
                            s.left_indent_pt = pl;
                            has_left_ind = true;
                        }
                    }
                    if !has_first_ind {
                        if let Some(pf) = raw_first_indent_opt.get(&pid).copied().flatten() {
                            s.first_line_indent_pt = pf;
                            has_first_ind = true;
                        }
                    }
                    if !has_ls {
                        if let Some(pls) = raw_linespace_opt.get(&pid).copied().flatten() {
                            s.line_spacing_multiple = Some(pls);
                            has_ls = true;
                        } else if *raw_clear_ls.get(&pid).unwrap_or(&false) {
                            has_ls = true;
                        }
                    }
                    if !has_border {
                        if let Some((bs, bw, bc, bo)) = raw_border_opt.get(&pid).copied().flatten()
                        {
                            s.border_sides = bs;
                            s.border_width_pt = bw;
                            s.border_color = bc;
                            s.border_offset_pt = bo;
                            has_border = true;
                        } else if *raw_clear_border.get(&pid).unwrap_or(&false) {
                            has_border = true;
                        }
                    }
                    if !has_keep_next {
                        if let Some(pkn) = raw_keep_next_opt.get(&pid).copied().flatten() {
                            s.keep_with_next = pkn;
                            has_keep_next = true;
                        }
                    }
                    if !has_page_break {
                        if let Some(ppb) = raw_page_break_opt.get(&pid).copied().flatten() {
                            s.page_break_before = ppb;
                            has_page_break = true;
                        }
                    }
                    if !has_callout {
                        if let Some(pc) = raw_callout_opt.get(&pid).copied().flatten() {
                            s.is_callout = pc;
                            has_callout = true;
                        }
                    }
                    if s.name.is_empty() && !p_style.name.is_empty() {
                        s.name = p_style.name.clone();
                    }
                    if s.identifier.is_empty() && !p_style.identifier.is_empty() {
                        s.identifier = p_style.identifier.clone();
                    }
                    if s.heading_level.is_none() {
                        s.heading_level = p_style.heading_level;
                    }
                    cur = p_style.parent;
                } else {
                    break;
                }
                hops += 1;
            }
        }

        if self.is_ios_touch_build() {
            for s in &mut styles {
                let was_empty = s.font_family.is_empty();
                if was_empty {
                    s.font_family = "Helvetica".to_string();
                }
                let substituted = !was_empty && normalize_ios_unavailable_font(&mut s.font_family);
                if substituted
                    || (s.font_family == "Helvetica"
                        && s.line_spacing_multiple
                            .is_none_or(|m| (m - 1.0).abs() < 0.01))
                {
                    let base = s.line_spacing_multiple.unwrap_or(1.0);
                    s.line_spacing_multiple = Some(base * 1.052);
                }
            }
        }

        Ok(styles)
    }

    /// Returns true when `Metadata/BuildVersionHistory.plist` records an iOS touch build
    /// (`T<digit>...`) as the latest authoring build, where desktop-only fonts such as
    /// `LucidaGrande` are absent and fall back to `Helvetica`.
    fn is_ios_touch_build(&self) -> bool {
        let Some(bytes) = self
            .package
            .raw_assets
            .get("Metadata/BuildVersionHistory.plist")
        else {
            return false;
        };
        let Ok(xml) = std::str::from_utf8(bytes) else {
            return false;
        };
        let mut last_entry: Option<&str> = None;
        let mut rest = xml;
        while let Some(start) = rest.find("<string>") {
            let after_open = &rest[start + 8..];
            let Some(end) = after_open.find("</string>") else {
                break;
            };
            let entry = after_open[..end].trim();
            if !entry.is_empty() {
                last_entry = Some(entry);
            }
            rest = &after_open[end + 9..];
        }
        last_entry.is_some_and(|entry| {
            let b = entry.as_bytes();
            b.len() >= 2 && b[0] == b'T' && b[1].is_ascii_digit()
        })
    }

    pub fn column_styles(&mut self) -> Result<BTreeMap<ObjectId, ColumnStyleSummary>, ModelError> {
        for comp in self.style_scan_component_keys()? {
            if let Some(slot) = self.package.iwa_components.get_mut(&comp) {
                let _ = slot.ensure_decoded()?;
            }
        }
        let all_map = self.decoded_object_map();
        let vec_objs: Vec<&ArchiveObject> = all_map.values().copied().collect();
        Ok(decode_column_styles_resolved(&vec_objs)?)
    }

    /// Decodes `TSWP.ColumnStylePropertiesArchive.f9` (`PaddingArchive`: `[left, top, right, bottom]`)
    /// with parent style inheritance for every `TSWP.ColumnStyleArchive` (`2024`).
    #[doc(hidden)]
    pub fn column_style_paddings(&mut self) -> Result<BTreeMap<ObjectId, [f32; 4]>, ModelError> {
        for comp in self.style_scan_component_keys()? {
            if let Some(slot) = self.package.iwa_components.get_mut(&comp) {
                let _ = slot.ensure_decoded()?;
            }
        }
        let all_map = self.decoded_object_map();
        let mut raw_pad: BTreeMap<ObjectId, Option<[f32; 4]>> = BTreeMap::new();
        let mut clear_pad: BTreeMap<ObjectId, bool> = BTreeMap::new();
        let mut parents: BTreeMap<ObjectId, ObjectId> = BTreeMap::new();
        for (&oid, &obj) in &all_map {
            if obj.primary_type() != Some(MSG_COLUMN_STYLE) {
                continue;
            }
            let Some(msg) = obj.primary_message() else {
                continue;
            };
            if let Some(sup_b) = msg.get_bytes(1) {
                if let Ok(sup) = RawMessage::decode(sup_b) {
                    if let Some(pb) = sup.get_bytes(3).or_else(|| sup.get_bytes(4)) {
                        if let Ok(pid) = decode_reference(pb) {
                            parents.insert(oid, pid);
                        }
                    }
                }
            }
            let props_opt = msg.get_bytes(11).and_then(|b| RawMessage::decode(b).ok());
            let pad = props_opt
                .as_ref()
                .and_then(|props| {
                    props
                        .get_bytes(9)
                        .and_then(|pb| RawMessage::decode(pb).ok())
                })
                .and_then(|pm| {
                    let l = pm
                        .get_f32(1)
                        .filter(|v| v.is_finite())
                        .unwrap_or(0.0)
                        .max(0.0);
                    let t = pm
                        .get_f32(2)
                        .filter(|v| v.is_finite())
                        .unwrap_or(0.0)
                        .max(0.0);
                    let r = pm
                        .get_f32(3)
                        .filter(|v| v.is_finite())
                        .unwrap_or(0.0)
                        .max(0.0);
                    let b = pm
                        .get_f32(4)
                        .filter(|v| v.is_finite())
                        .unwrap_or(0.0)
                        .max(0.0);
                    if l > 0.0 || t > 0.0 || r > 0.0 || b > 0.0 {
                        Some([l.min(288.0), t.min(288.0), r.min(288.0), b.min(288.0)])
                    } else {
                        None
                    }
                });
            let pad_null = props_opt
                .as_ref()
                .is_some_and(|props| props.get_bool(8) == Some(true))
                && pad.is_none();
            raw_pad.insert(oid, pad);
            clear_pad.insert(oid, pad_null);
        }
        let max_hops = SecurityBudget::strict_default().max_idref_hops();
        let mut out = BTreeMap::new();
        for (&oid, &own) in &raw_pad {
            let mut resolved = own;
            let mut stopped = *clear_pad.get(&oid).unwrap_or(&false);
            let mut cur = parents.get(&oid).copied();
            let mut hops = 0usize;
            let mut visited = BTreeSet::new();
            visited.insert(oid);
            while !stopped && resolved.is_none() && hops < max_hops {
                let Some(pid) = cur else {
                    break;
                };
                if !visited.insert(pid) {
                    break;
                }
                resolved = raw_pad.get(&pid).copied().flatten();
                if resolved.is_none() && *clear_pad.get(&pid).unwrap_or(&false) {
                    stopped = true;
                }
                cur = parents.get(&pid).copied();
                hops += 1;
            }
            if let Some(p) = resolved {
                out.insert(oid, p);
            }
        }
        Ok(out)
    }

    pub fn sections(&mut self) -> Result<Vec<PagesSection>, ModelError> {
        let snap = self.read_body_snapshot()?;
        let col_styles = self.column_styles()?;
        let _ = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        let obj_map = self.decoded_object_map();
        let total_u16 = snap.text.encode_utf16().count() as u32;

        let mut boundaries: Vec<u32> = vec![0];
        for r in &snap.section_runs {
            boundaries.push(r.utf16_index.min(total_u16));
        }
        for r in &snap.column_runs {
            boundaries.push(r.utf16_index.min(total_u16));
        }
        let mut cur_u16 = 0u32;
        let mut chars_it = snap.text.chars().peekable();
        while let Some(ch) = chars_it.next() {
            let w = ch.len_utf16() as u32;
            if ch == SECTION_BREAK_CHAR {
                let next_nl = if chars_it.peek() == Some(&'\n') { 1 } else { 0 };
                let bnd = (cur_u16 + w + next_nl).min(total_u16);
                boundaries.push(bnd);
            }
            cur_u16 += w;
        }
        boundaries.sort_unstable();
        boundaries.dedup();

        let mut out = Vec::with_capacity(boundaries.len());
        for (i, &start_u16) in boundaries.iter().enumerate() {
            let end_u16 = boundaries.get(i + 1).copied().unwrap_or(total_u16);
            if i > 0 && start_u16 == end_u16 && start_u16 == total_u16 {
                continue;
            }
            let sec_id = snap
                .section_runs
                .iter()
                .rev()
                .find(|r| r.utf16_index <= start_u16 && r.style_id.is_some())
                .and_then(|r| r.style_id)
                .unwrap_or(ObjectId(4));
            let (name, mut start_kind, inherit_hf) = obj_map
                .get(&sec_id)
                .and_then(|o| decode_section_object(o).ok().flatten())
                .unwrap_or_else(|| {
                    (
                        format!("Section {}", i + 1),
                        if i == 0 {
                            SectionStartKind::NextPage
                        } else {
                            SectionStartKind::ContinuousSamePage
                        },
                        true,
                    )
                });
            let explicit_sec_change = i > 0
                && snap
                    .section_runs
                    .iter()
                    .any(|r| r.utf16_index == start_u16 && r.style_id.is_some());
            let col_style_id = snap
                .column_runs
                .iter()
                .rev()
                .find(|r| r.utf16_index <= start_u16 && r.style_id.is_some())
                .and_then(|r| r.style_id);
            let col_summary = col_style_id.and_then(|cid| col_styles.get(&cid));
            if i > 0 && !explicit_sec_change && col_summary.map(|c| c.continuous).unwrap_or(true) {
                start_kind = SectionStartKind::ContinuousSamePage;
            }
            let columns = col_summary
                .map(|c| c.columns.clone())
                .unwrap_or_else(ColumnLayoutSpec::single);
            let show_rule = col_summary.map(|c| c.show_column_rule).unwrap_or(false);

            let bg_col = obj_map
                .get(&sec_id)
                .and_then(|o| decode_section_background_color(o));
            out.push(PagesSection {
                section_id: sec_id,
                column_style_id: col_style_id,
                utf16_start: start_u16,
                utf16_end: end_u16,
                name,
                start_kind,
                inherit_previous_header_footer: inherit_hf,
                columns,
                show_column_rule: show_rule,
                background_color: bg_col,
            });
        }
        if out.is_empty() {
            out.push(PagesSection {
                section_id: ObjectId(4),
                column_style_id: None,
                utf16_start: 0,
                utf16_end: total_u16,
                name: "Section 1".to_string(),
                start_kind: SectionStartKind::NextPage,
                inherit_previous_header_footer: true,
                columns: ColumnLayoutSpec::single(),
                show_column_rule: false,
                background_color: None,
            });
        }
        Ok(out)
    }

    pub fn annotation_authors(&mut self) -> Result<Vec<AnnotationAuthorInfo>, ModelError> {
        let keys: Vec<String> = self
            .package
            .iwa_components
            .keys()
            .filter(|k| k.starts_with("Index/AnnotationAuthor") || *k == "Index/Document.iwa")
            .cloned()
            .collect();
        for key in keys {
            if let Some(slot) = self.package.iwa_components.get_mut(&key) {
                let _ = slot.ensure_decoded()?;
            }
        }
        let mut out = Vec::new();
        for slot in self.package.iwa_components.values() {
            if let ComponentSlot::Decoded { objects, .. } = slot {
                for obj in objects {
                    if matches!(
                        obj.primary_type(),
                        Some(MSG_ANNOTATION_AUTHOR | MSG_ANNOTATION_AUTHOR_LEGACY)
                    ) {
                        if let Some(m) = obj.primary_message() {
                            let name = m.get_str(1)?.unwrap_or("Author").to_string();
                            let color = m
                                .get_bytes(2)
                                .and_then(|b| RgbaColor::from_tsp_color_bytes(b).ok())
                                .unwrap_or(RgbaColor {
                                    r: 251,
                                    g: 191,
                                    b: 36,
                                    a: 255,
                                });
                            out.push(AnnotationAuthorInfo {
                                id: obj.id,
                                name,
                                color,
                            });
                        }
                    }
                }
            }
        }
        out.sort_by_key(|a| a.id.0);
        out.dedup_by_key(|a| a.id);
        Ok(out)
    }

    pub fn set_section_background_color(
        &mut self,
        section_id: ObjectId,
        color: Option<RgbaColor>,
    ) -> Result<bool, ModelError> {
        self.meta_generation = self.meta_generation.wrapping_add(1);
        let doc_objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .decode_mut()?;
        let mut found = false;
        for o in doc_objs.iter_mut() {
            if o.id == section_id && o.primary_type() == Some(MSG_SECTION) {
                set_section_object_background_color(o, color);
                found = true;
            }
        }
        Ok(found)
    }

    pub fn serialize_with_body_snapshot_zip_bytes(
        &self,
        snap: &BodyStorageSnapshot,
    ) -> Result<Vec<u8>, ModelError> {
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
        let doc_slot = self
            .package
            .iwa_components
            .get("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?;
        let mut doc_objs = match doc_slot {
            ComponentSlot::Decoded { objects, .. } => objects.clone(),
            ComponentSlot::Clean(raw) => pgx2_wire::decode_iwa_objects(raw)?,
            _ => return Err(ModelError::NotPagesDocument),
        };
        let storage = doc_objs
            .iter_mut()
            .find(|o| o.id == self.body_storage_id)
            .ok_or(ModelError::MissingBodyStorage)?;
        let msg = storage
            .primary_message_mut()
            .ok_or(ModelError::MissingBodyStorage)?;
        crate::doc_objects::write_snapshot_into_storage_msg(msg, snap);
        let doc_iwa_bytes = pgx2_wire::encode_iwa_objects(&doc_objs);
        Ok(self
            .package
            .to_zip_bytes_with_override(Some(("Index/Document.iwa", &doc_iwa_bytes)))?)
    }

    pub fn clone_with_body_snapshot(
        &self,
        snapshot: &BodyStorageSnapshot,
    ) -> Result<PagesPackage, ModelError> {
        let mut cloned_pkg = self.package.clone();
        let mut temp_doc = PagesDocument {
            package: cloned_pkg,
            body_storage_id: self.body_storage_id,
            stylesheet_id: self.stylesheet_id,
            meta_generation: self.meta_generation.wrapping_add(1),
            object_index_cache: std::sync::RwLock::new((0, 0, BTreeMap::new())),
        };
        temp_doc.write_body_snapshot(snapshot)?;
        cloned_pkg = temp_doc.package;
        Ok(cloned_pkg)
    }

    pub fn create_column_style(
        &mut self,
        name: &str,
        continuous: bool,
        columns: &ColumnLayoutSpec,
        show_column_rule: bool,
    ) -> Result<ObjectId, ModelError> {
        let id = self.allocate_object_id()?;
        let obj = build_column_style_object(
            id,
            self.stylesheet_id,
            name,
            "",
            continuous,
            columns,
            show_column_rule,
        );
        self.upsert_stylesheet_style(obj)?;
        Ok(id)
    }

    pub fn create_section(
        &mut self,
        name: &str,
        start_kind: SectionStartKind,
    ) -> Result<ObjectId, ModelError> {
        let id = self.allocate_object_id()?;
        let obj = build_section_object(id, name, start_kind, true);
        self.upsert_document_objects(vec![obj])?;
        Ok(id)
    }

    pub fn floating_shapes(&mut self) -> Result<Vec<FloatingShape>, ModelError> {
        let snap = self.read_body_snapshot()?;
        for comp in self.style_scan_component_keys()? {
            if let Some(slot) = self.package.iwa_components.get_mut(&comp) {
                let _ = slot.ensure_decoded()?;
            }
        }
        let all_map = self.decoded_object_map();
        let fd_id = all_map
            .values()
            .find(|o| o.primary_type() == Some(MSG_TP_DOCUMENT))
            .and_then(|o| o.primary_message())
            .and_then(|m| m.get_bytes(3))
            .and_then(|b| decode_reference(b).ok());
        decode_all_floating_shapes(fd_id, &snap.attachment_runs, &all_map)
    }

    pub fn register_floating_shape(&mut self, shape: &FloatingShape) -> Result<(), ModelError> {
        let (doc_objs, style_opt) = encode_floating_shape_objects(shape, self.stylesheet_id);
        if let Some(st_obj) = style_opt {
            self.upsert_stylesheet_style(st_obj)?;
        }
        self.upsert_document_objects(doc_objs)?;

        if let ShapeAnchor::PageFloating { page_index } = shape.anchor {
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
            if !list.contains(&shape.shape_id) {
                list.push(shape.shape_id);
            }
            let fd_obj = build_floating_drawables_archive(fd_id, &by_page);
            self.upsert_document_objects(vec![fd_obj])?;
        }
        Ok(())
    }

    pub fn update_floating_shape_text(
        &mut self,
        shape_id: ObjectId,
        new_text: &str,
    ) -> Result<(), ModelError> {
        self.meta_generation = self.meta_generation.wrapping_add(1);
        let shapes = self.floating_shapes()?;
        let target = shapes
            .iter()
            .find(|s| s.shape_id == shape_id)
            .ok_or(ModelError::MissingBodyStorage)?;
        let st_id = target.storage_id;
        let doc_objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .decode_mut()?;
        let st = doc_objs
            .iter_mut()
            .find(|o| o.id == st_id && o.primary_type() == Some(MSG_STORAGE))
            .ok_or(ModelError::MissingBodyStorage)?;
        if let Some(m) = st.primary_message_mut() {
            m.set_str(3, new_text);
        }
        Ok(())
    }

    pub fn synthesize_alignment_variation(
        &mut self,
        parent_style_id: ObjectId,
        alignment: TextAlignment,
    ) -> Result<ObjectId, ModelError> {
        let existing = self.paragraph_styles()?.into_iter().find(|s| {
            s.is_variation
                && !s.is_callout
                && s.parent == Some(parent_style_id)
                && s.alignment == alignment
        });
        if let Some(hit) = existing {
            return Ok(hit.id);
        }

        let parent_info = self
            .paragraph_styles()?
            .into_iter()
            .find(|s| s.id == parent_style_id);
        let (keep_next, space_before, space_after, font_size, bold_h) = match parent_info {
            Some(p) => (
                p.keep_with_next,
                p.space_before_pt,
                p.space_after_pt,
                p.font_size_pt,
                p.bold_heading,
            ),
            None => (false, 0.0, 6.0, 11.0, false),
        };

        let new_id = self.allocate_object_id()?;
        let ss_id = self.stylesheet_id;
        let variation_obj = build_paragraph_style_full(
            new_id,
            ss_id,
            "본문 정렬 변형",
            "",
            Some(parent_style_id),
            true,
            alignment,
            keep_next,
            false,
            false,
            0.0,
            0.0,
            space_before,
            space_after,
            font_size,
            bold_h,
        );
        self.upsert_stylesheet_style(variation_obj)?;
        Ok(new_id)
    }

    /// Decodes native `10024` (`TSWP.DropCapStyleArchive`) styles with bounded parent inheritance.
    #[doc(hidden)]
    pub fn drop_cap_styles(
        &mut self,
    ) -> Result<BTreeMap<ObjectId, DropCapStyleSummary>, ModelError> {
        let mut raw: BTreeMap<ObjectId, DropCapStyleSummary> = BTreeMap::new();
        let mut parents: BTreeMap<ObjectId, ObjectId> = BTreeMap::new();
        let mut explicit_shape_enabled: BTreeMap<ObjectId, bool> = BTreeMap::new();

        let scan_comps = self.style_scan_component_keys()?;
        for comp in scan_comps {
            let Some(slot) = self.package.iwa_components.get_mut(&comp) else {
                continue;
            };
            for obj in slot.ensure_decoded()? {
                if obj.primary_type() != Some(10_024) || raw.contains_key(&obj.id) {
                    continue;
                }
                let Some(m) = obj.primary_message() else {
                    continue;
                };
                let mut summary = DropCapStyleSummary {
                    id: obj.id,
                    ..DropCapStyleSummary::default()
                };
                if let Some(sup_b) = m.get_bytes(1) {
                    if let Ok(sup) = RawMessage::decode(sup_b) {
                        if let Ok(Some(n)) = sup.get_str(1) {
                            summary.name = n.to_string();
                        }
                        if let Ok(Some(ident)) = sup.get_str(2) {
                            summary.identifier = ident.to_string();
                        }
                        if let Some(pid) = sup.get_bytes(3).and_then(|b| decode_reference(b).ok()) {
                            summary.parent = Some(pid);
                            parents.insert(obj.id, pid);
                        }
                    }
                }
                let has_f12 = m.get_bytes(12).is_some();
                if let Some(props_b) = m.get_bytes(11) {
                    if let Ok(pm) = RawMessage::decode(props_b) {
                        if let Ok(Some(fam)) = pm.get_str(5) {
                            if !fam.is_empty() {
                                summary.font_family = Some(fam.to_string());
                            }
                        }
                        if let Some(cb) = pm.get_bytes(7) {
                            if let Ok(c) = RgbaColor::from_tsp_color_bytes(cb) {
                                summary.font_color_rgba = Some(c);
                            }
                        }
                        if has_f12 {
                            if let Some(b) = pm.get_bool(1) {
                                summary.bold = Some(b);
                            }
                            if let Some(it) = pm.get_bool(2) {
                                summary.italic = Some(it);
                            }
                            if summary.font_color_rgba.is_none() {
                                if let Some(fill_b) = pm.get_bytes(46) {
                                    if let Ok(fill_m) = RawMessage::decode(fill_b) {
                                        summary.font_color_rgba = fill_m
                                            .get_bytes(1)
                                            .and_then(|cb| RgbaColor::from_tsp_color_bytes(cb).ok())
                                            .or_else(|| {
                                                RgbaColor::from_tsp_color_bytes(fill_b).ok()
                                            });
                                    }
                                }
                            }
                        } else if summary.font_family.is_none() && summary.font_color_rgba.is_none()
                        {
                            if let Some(dt) = pm.get_varint(1) {
                                summary.drop_cap_type = dt as u32;
                            }
                            if let Some(lines) = pm.get_varint(2) {
                                summary.number_of_lines = Some((lines as u32).clamp(1, 12));
                            }
                            if let Some(chars) = pm.get_varint(3) {
                                summary.number_of_characters = Some((chars as u32).clamp(1, 12));
                            }
                            if let Some(raised) = pm.get_varint(4) {
                                summary.number_of_raised_lines = Some((raised as u32).min(12));
                            }
                            if let Some(wt) = pm.get_varint(5) {
                                summary.wrap_type = wt as u32;
                            }
                            if let Some(pad) = pm.get_f32(6).filter(|v| v.is_finite() && *v >= 0.0)
                            {
                                summary.padding_pt = Some(pad);
                            }
                            if let Some(sc) = pm.get_f32(7).filter(|v| v.is_finite() && *v > 0.1) {
                                summary.character_scale = Some(sc);
                            }
                            if let Some(outd) = pm.get_bool(8) {
                                summary.outdent = Some(outd);
                            }
                            if let Some(cr) = pm.get_f32(9).filter(|v| v.is_finite() && *v >= 0.0) {
                                summary.corner_radius_pt = Some(cr);
                            }
                            if let Some(bg_b) = pm.get_bytes(10) {
                                if let Ok(bg_m) = RawMessage::decode(bg_b) {
                                    summary.background_fill_rgba = bg_m
                                        .get_bytes(1)
                                        .and_then(|cb| RgbaColor::from_tsp_color_bytes(cb).ok())
                                        .or_else(|| RgbaColor::from_tsp_color_bytes(bg_b).ok());
                                    if summary.background_fill_rgba.is_some() {
                                        summary.shape_enabled = true;
                                    }
                                }
                            }
                        }
                    }
                }
                if let Some(f12_b) = m.get_bytes(12) {
                    if let Ok(f12) = RawMessage::decode(f12_b) {
                        if let Some(dc_b) = f12.get_bytes(1) {
                            if let Ok(dc_m) = RawMessage::decode(dc_b) {
                                if let Some(dt) = dc_m.get_varint(1) {
                                    summary.drop_cap_type = dt as u32;
                                }
                                if let Some(lines) = dc_m.get_varint(2) {
                                    summary.number_of_lines = Some((lines as u32).clamp(1, 12));
                                }
                                if let Some(raised) = dc_m.get_varint(3) {
                                    summary.number_of_raised_lines = Some((raised as u32).min(12));
                                }
                                if let Some(wt) = dc_m.get_varint(6) {
                                    summary.wrap_type = wt as u32;
                                }
                                if let Some(se) = dc_m.get_bool(7) {
                                    summary.shape_enabled = se;
                                    explicit_shape_enabled.insert(obj.id, se);
                                }
                                if let Some(chars) = dc_m.get_varint(10) {
                                    summary.number_of_characters =
                                        Some((chars as u32).clamp(1, 12));
                                }
                                if let Some(outd) = dc_m.get_f64(11) {
                                    if outd.is_finite() {
                                        summary.outdent_fraction = Some(outd);
                                        summary.outdent = Some(outd > 0.01);
                                    }
                                }
                                if let Some(pad) =
                                    dc_m.get_f64(12).filter(|v| v.is_finite() && *v >= 0.0)
                                {
                                    summary.padding_pt = Some(pad as f32);
                                }
                                if let Some(cr) =
                                    dc_m.get_f64(13).filter(|v| v.is_finite() && *v >= 0.0)
                                {
                                    summary.corner_radius_pt = Some(cr as f32);
                                }
                                if let Some(sc) =
                                    dc_m.get_f64(14).filter(|v| v.is_finite() && *v > 0.1)
                                {
                                    summary.character_scale = Some(sc as f32);
                                }
                            }
                        }
                        if let Some(stroke_b) = f12.get_bytes(3) {
                            if let Ok(sm) = RawMessage::decode(stroke_b) {
                                if let Some(cb) = sm.get_bytes(1) {
                                    if let Ok(c) = RgbaColor::from_tsp_color_bytes(cb) {
                                        summary.border_stroke_rgba = Some(c);
                                    }
                                }
                                if let Some(w) =
                                    sm.get_f32(2).filter(|v| v.is_finite() && *v >= 0.0)
                                {
                                    summary.border_stroke_width_pt = Some(w);
                                }
                            }
                        }
                        if summary.background_fill_rgba.is_none() {
                            if let Some(fill_b) = f12.get_bytes(5) {
                                if let Ok(fill_m) = RawMessage::decode(fill_b) {
                                    summary.background_fill_rgba = fill_m
                                        .get_bytes(1)
                                        .and_then(|cb| RgbaColor::from_tsp_color_bytes(cb).ok())
                                        .or_else(|| RgbaColor::from_tsp_color_bytes(fill_b).ok());
                                }
                            }
                        }
                        if summary.font_color_rgba.is_none() {
                            if let Some(cb) = f12.get_bytes(7) {
                                if let Ok(c) = RgbaColor::from_tsp_color_bytes(cb) {
                                    summary.font_color_rgba = Some(c);
                                }
                            }
                        }
                    }
                }
                raw.insert(obj.id, summary);
            }
        }

        let max_hops = SecurityBudget::strict_default().max_idref_hops();
        let mut out = BTreeMap::new();
        for (&id, base) in &raw {
            let mut merged = base.clone();
            let mut cur = parents.get(&id).copied();
            let mut hops = 0usize;
            let mut visited = BTreeSet::new();
            visited.insert(id);
            while let Some(pid) = cur {
                if hops >= max_hops || !visited.insert(pid) {
                    break;
                }
                if let Some(p) = raw.get(&pid) {
                    if merged.number_of_lines.is_none() {
                        merged.number_of_lines = p.number_of_lines;
                    }
                    if merged.number_of_characters.is_none() {
                        merged.number_of_characters = p.number_of_characters;
                    }
                    if merged.number_of_raised_lines.is_none() {
                        merged.number_of_raised_lines = p.number_of_raised_lines;
                    }
                    if merged.padding_pt.is_none() {
                        merged.padding_pt = p.padding_pt;
                    }
                    if merged.character_scale.is_none() {
                        merged.character_scale = p.character_scale;
                    }
                    if merged.outdent.is_none() {
                        merged.outdent = p.outdent;
                    }
                    if merged.corner_radius_pt.is_none() {
                        merged.corner_radius_pt = p.corner_radius_pt;
                    }
                    if merged.background_fill_rgba.is_none() {
                        merged.background_fill_rgba = p.background_fill_rgba;
                    }
                    if merged.font_family.is_none() {
                        merged.font_family = p.font_family.clone();
                    }
                    if merged.font_color_rgba.is_none() {
                        merged.font_color_rgba = p.font_color_rgba;
                    }
                    if merged.bold.is_none() {
                        merged.bold = p.bold;
                    }
                    if merged.italic.is_none() {
                        merged.italic = p.italic;
                    }
                    if !explicit_shape_enabled.contains_key(&id)
                        && !merged.shape_enabled
                        && p.shape_enabled
                    {
                        merged.shape_enabled = true;
                    }
                    if merged.outdent_fraction.is_none() {
                        merged.outdent_fraction = p.outdent_fraction;
                    }
                    if merged.border_stroke_rgba.is_none() {
                        merged.border_stroke_rgba = p.border_stroke_rgba;
                    }
                    if merged.border_stroke_width_pt.is_none() {
                        merged.border_stroke_width_pt = p.border_stroke_width_pt;
                    }
                }
                cur = parents.get(&pid).copied();
                hops += 1;
            }
            out.insert(id, merged);
        }
        Ok(out)
    }

    /// Decodes body-storage drop-cap style runs (`TSWP.StorageArchive` field `28`), resolving each
    /// UTF-16 paragraph start offset to its inherited `DropCapStyleSummary`.
    #[doc(hidden)]
    pub fn body_drop_cap_runs(&mut self) -> Result<BTreeMap<u32, DropCapStyleSummary>, ModelError> {
        let drop_cap_styles = self.drop_cap_styles()?;
        if drop_cap_styles.is_empty() {
            return Ok(BTreeMap::new());
        }
        let body_id = self.body_storage_id;
        let doc_objs = self
            .package
            .iwa_components
            .get_mut("Index/Document.iwa")
            .ok_or(ModelError::NotPagesDocument)?
            .ensure_decoded()?;
        let mut out = BTreeMap::new();
        if let Some(storage) = doc_objs
            .iter()
            .find(|o| o.id == body_id && o.primary_type() == Some(MSG_STORAGE))
        {
            if let Some(msg) = storage.primary_message() {
                if let Some(b28) = msg.get_bytes(28) {
                    if let Ok(runs) = decode_object_attribute_table(b28) {
                        for r in runs {
                            if let Some(dc_id) = r.style_id {
                                if let Some(summary) = drop_cap_styles.get(&dc_id) {
                                    out.insert(r.utf16_index, summary.clone());
                                }
                            }
                        }
                    }
                }
            }
        }
        Ok(out)
    }

    /// Resolves `TSWP.DropCapStyleArchive` (`10024`) summaries keyed by paragraph style ID,
    /// propagating parent inheritance across paragraph styles.
    #[doc(hidden)]
    pub fn paragraph_drop_cap_styles(
        &mut self,
    ) -> Result<BTreeMap<ObjectId, DropCapStyleSummary>, ModelError> {
        let drop_cap_styles = self.drop_cap_styles()?;
        if drop_cap_styles.is_empty() {
            return Ok(BTreeMap::new());
        }
        let mut direct: BTreeMap<ObjectId, ObjectId> = BTreeMap::new();
        let mut parents: BTreeMap<ObjectId, ObjectId> = BTreeMap::new();
        let mut para_ids: Vec<ObjectId> = Vec::new();

        let scan_comps = self.style_scan_component_keys()?;
        for comp in scan_comps {
            let Some(slot) = self.package.iwa_components.get_mut(&comp) else {
                continue;
            };
            for obj in slot.ensure_decoded()? {
                if obj.primary_type() != Some(MSG_PARA_STYLE) {
                    continue;
                }
                let Some(msg) = obj.primary_message() else {
                    continue;
                };
                if parents.contains_key(&obj.id) || direct.contains_key(&obj.id) {
                    continue;
                }
                para_ids.push(obj.id);
                if let Some(sup_b) = msg.get_bytes(1) {
                    if let Ok(sup) = RawMessage::decode(sup_b) {
                        if let Some(pid) = sup.get_bytes(3).and_then(|b| decode_reference(b).ok()) {
                            parents.insert(obj.id, pid);
                        }
                    }
                }
                if let Some(props_b) = msg.get_bytes(12) {
                    if let Ok(props_msg) = RawMessage::decode(props_b) {
                        if props_msg.get_bool(43).is_none() {
                            if let Some(dc_ref) = props_msg
                                .get_bytes(43)
                                .and_then(|b| decode_reference(b).ok())
                            {
                                if drop_cap_styles.contains_key(&dc_ref) {
                                    direct.insert(obj.id, dc_ref);
                                }
                            }
                        }
                    }
                }
            }
        }

        let max_hops = SecurityBudget::strict_default().max_idref_hops();
        let mut out = BTreeMap::new();
        for id in para_ids {
            let mut cur = Some(id);
            let mut hops = 0usize;
            let mut visited = BTreeSet::new();
            while let Some(cid) = cur {
                if hops >= max_hops || !visited.insert(cid) {
                    break;
                }
                if let Some(dc_id) = direct.get(&cid) {
                    if let Some(summary) = drop_cap_styles.get(dc_id) {
                        out.insert(id, summary.clone());
                    }
                    break;
                }
                cur = parents.get(&cid).copied();
                hops += 1;
            }
        }
        Ok(out)
    }

    /// Decodes extended `TSWP.ParagraphStylePropertiesArchive` properties with bounded parent inheritance.
    #[doc(hidden)]
    pub fn extended_paragraph_styles(
        &mut self,
    ) -> Result<BTreeMap<ObjectId, ExtendedParagraphStyle>, ModelError> {
        let drop_cap_styles = self.drop_cap_styles()?;
        let mut raw: BTreeMap<ObjectId, ExtendedParagraphStyle> = BTreeMap::new();
        let mut has_ls: BTreeMap<ObjectId, bool> = BTreeMap::new();
        let mut has_ri: BTreeMap<ObjectId, bool> = BTreeMap::new();
        let mut has_tabs: BTreeMap<ObjectId, bool> = BTreeMap::new();
        let mut has_def_tab: BTreeMap<ObjectId, bool> = BTreeMap::new();
        let mut has_fill: BTreeMap<ObjectId, bool> = BTreeMap::new();
        let mut has_rtl: BTreeMap<ObjectId, bool> = BTreeMap::new();
        let mut parents: BTreeMap<ObjectId, ObjectId> = BTreeMap::new();
        let mut drop_caps: BTreeMap<ObjectId, u32> = drop_cap_styles
            .iter()
            .filter_map(|(&id, dc)| dc.number_of_lines.map(|lines| (id, lines)))
            .collect();

        let scan_comps = self.style_scan_component_keys()?;
        for comp in scan_comps {
            let Some(slot) = self.package.iwa_components.get_mut(&comp) else {
                continue;
            };
            for obj in slot.ensure_decoded()? {
                if obj.primary_type() == Some(10_024) {
                    if let Some(m) = obj.primary_message() {
                        if let Some(props_b) = m.get_bytes(11) {
                            if let Ok(pm) = RawMessage::decode(props_b) {
                                if let Some(lines) = pm.get_varint(2) {
                                    drop_caps.insert(obj.id, (lines as u32).clamp(1, 12));
                                }
                            }
                        }
                    }
                    continue;
                }
                if obj.primary_type() != Some(MSG_PARA_STYLE) || raw.contains_key(&obj.id) {
                    continue;
                }
                let Some(msg) = obj.primary_message() else {
                    continue;
                };
                if let Some(sup_b) = msg.get_bytes(1) {
                    if let Ok(sup) = RawMessage::decode(sup_b) {
                        if let Some(pid) = sup.get_bytes(3).and_then(|b| decode_reference(b).ok()) {
                            parents.insert(obj.id, pid);
                        }
                    }
                }
                let props_msg = match msg.get_bytes(12) {
                    Some(b) => RawMessage::decode(b)?,
                    None => RawMessage::default(),
                };
                let mut ext = ExtendedParagraphStyle {
                    id: obj.id,
                    ..ExtendedParagraphStyle::default()
                };
                if let Some(ls_b) = props_msg.get_bytes(13) {
                    if let Ok(ls) = RawMessage::decode(ls_b) {
                        let mode = ls.get_varint(1).unwrap_or(0);
                        let amt = ls.get_f32(2);
                        ext.baseline_rule = ls.get_f32(3).filter(|v| v.is_finite() && *v > 0.0);
                        ext.line_spacing = match mode {
                            0 => {
                                let m = amt.unwrap_or(1.0);
                                if m.is_finite() && m > 0.1 && m < 10.0 {
                                    Some(LineSpacingMode::Multiple(m))
                                } else {
                                    Some(LineSpacingMode::Multiple(1.0))
                                }
                            }
                            1 => amt
                                .filter(|&v| v.is_finite() && v > 0.5 && v < 400.0)
                                .map(LineSpacingMode::AtLeastPt),
                            2 => amt
                                .filter(|&v| v.is_finite() && v > 0.5 && v < 400.0)
                                .map(LineSpacingMode::ExactPt),
                            3 => amt
                                .filter(|&v| v.is_finite() && v > 0.5 && v < 400.0)
                                .map(LineSpacingMode::MaximumPt),
                            4 => amt
                                .filter(|&v| v.is_finite() && (-50.0..400.0).contains(&v))
                                .map(LineSpacingMode::BetweenPt),
                            _ => amt
                                .filter(|&v| v.is_finite() && v > 0.1 && v < 10.0)
                                .map(LineSpacingMode::Multiple),
                        };
                        if ext.line_spacing.is_some() || ext.baseline_rule.is_some() {
                            has_ls.insert(obj.id, true);
                        }
                    }
                } else if props_msg.get_bool(12) == Some(true) {
                    has_ls.insert(obj.id, true);
                }
                if let Some(ri) = props_msg.get_f32(19) {
                    if ri.is_finite() && ri >= 0.0 {
                        ext.right_indent_pt = ri;
                        has_ri.insert(obj.id, true);
                    }
                }
                if let Some(dt) = props_msg.get_f32(4) {
                    if dt.is_finite() && dt > 1.0 {
                        ext.default_tab_stops_pt = dt;
                        has_def_tab.insert(obj.id, true);
                    }
                }
                if props_msg.get_bool(24) == Some(true) && props_msg.get_bytes(25).is_none() {
                    has_tabs.insert(obj.id, true);
                } else if let Some(tabs_b) =
                    props_msg.get_bytes(25).or_else(|| props_msg.get_bytes(22))
                {
                    if let Ok(tm) = RawMessage::decode(tabs_b) {
                        let mut parsed_tabs = Vec::new();
                        for tb in tm.get_all_bytes(1).into_iter().take(64) {
                            if let Ok(t) = RawMessage::decode(tb) {
                                if let Some(pos) = t.get_f32(1) {
                                    if pos.is_finite() && pos >= 0.0 {
                                        let alignment = TabStopAlignment::from_u64(
                                            t.get_varint(2).unwrap_or(0),
                                        );
                                        let leader: String = t
                                            .get_str(3)
                                            .ok()
                                            .flatten()
                                            .unwrap_or("")
                                            .chars()
                                            .take(4)
                                            .collect();
                                        parsed_tabs.push(TabStopSpec {
                                            position_pt: pos,
                                            alignment,
                                            leader,
                                        });
                                    }
                                }
                            }
                        }
                        if !parsed_tabs.is_empty() {
                            ext.tabs = parsed_tabs;
                            has_tabs.insert(obj.id, true);
                        }
                    }
                }
                if let Some(fb) = props_msg.get_bytes(6) {
                    if !fb.is_empty() {
                        if let Ok(c) = RgbaColor::from_tsp_color_bytes(fb) {
                            ext.paragraph_fill_rgba = Some(c);
                            has_fill.insert(obj.id, true);
                        }
                    }
                } else if props_msg.get_bool(5) == Some(true) {
                    has_fill.insert(obj.id, true);
                }
                if let Some(hyp) = props_msg.get_varint(8) {
                    ext.hyphenate = Some(hyp != 0);
                }
                if let Some(klt) = props_msg.get_bool(9) {
                    ext.keep_lines_together = Some(klt);
                }
                if let Some(wc) = props_msg.get_bool(26) {
                    ext.widow_control = Some(wc);
                }
                if let Some(wd) = props_msg.get_varint(38) {
                    if wd == 1 || wd == 2 {
                        ext.writing_direction_rtl = true;
                        has_rtl.insert(obj.id, true);
                    } else if wd == 0 {
                        has_rtl.insert(obj.id, true);
                    }
                } else if let Some(char_props_b) = msg.get_bytes(11) {
                    if let Ok(cp) = RawMessage::decode(char_props_b) {
                        if let Some(wd) = cp.get_varint(35) {
                            if wd == 1 || wd == 2 {
                                ext.writing_direction_rtl = true;
                                has_rtl.insert(obj.id, true);
                            } else if wd == 0 {
                                has_rtl.insert(obj.id, true);
                            }
                        }
                    }
                }
                if let Some(show_bm) = props_msg.get_bool(43) {
                    ext.show_in_bookmarks_list = Some(show_bm);
                } else if let Some(dc_ref) = props_msg
                    .get_bytes(43)
                    .and_then(|b| decode_reference(b).ok())
                {
                    if let Some(&lines) = drop_caps.get(&dc_ref) {
                        ext.drop_cap_lines = Some(lines);
                    }
                }
                if let Some(bp) = props_msg.get_varint(45) {
                    ext.border_positions = Some(bp as u32);
                }
                if let Some(rc) = props_msg.get_bool(46) {
                    ext.rounded_corners = Some(rc);
                }
                raw.insert(obj.id, ext);
            }
        }

        let max_hops = SecurityBudget::strict_default().max_idref_hops();
        let mut out = BTreeMap::new();
        for (&id, base) in &raw {
            let mut merged = base.clone();
            let mut m_ls = *has_ls.get(&id).unwrap_or(&false);
            let mut m_ri = *has_ri.get(&id).unwrap_or(&false);
            let mut m_tabs = *has_tabs.get(&id).unwrap_or(&false);
            let mut m_def_tab = *has_def_tab.get(&id).unwrap_or(&false);
            let mut m_fill = *has_fill.get(&id).unwrap_or(&false);
            let mut m_rtl = *has_rtl.get(&id).unwrap_or(&false);
            let mut cur = parents.get(&id).copied();
            let mut hops = 0usize;
            let mut visited = BTreeSet::new();
            visited.insert(id);
            while let Some(pid) = cur {
                if hops >= max_hops || !visited.insert(pid) {
                    break;
                }
                if let Some(p) = raw.get(&pid) {
                    if !m_ls && *has_ls.get(&pid).unwrap_or(&false) {
                        merged.line_spacing = p.line_spacing;
                        merged.baseline_rule = p.baseline_rule;
                        m_ls = true;
                    }
                    if !m_ri && *has_ri.get(&pid).unwrap_or(&false) {
                        merged.right_indent_pt = p.right_indent_pt;
                        m_ri = true;
                    }
                    if !m_tabs && *has_tabs.get(&pid).unwrap_or(&false) {
                        merged.tabs = p.tabs.clone();
                        m_tabs = true;
                    }
                    if !m_def_tab && *has_def_tab.get(&pid).unwrap_or(&false) {
                        merged.default_tab_stops_pt = p.default_tab_stops_pt;
                        m_def_tab = true;
                    }
                    if !m_fill && *has_fill.get(&pid).unwrap_or(&false) {
                        merged.paragraph_fill_rgba = p.paragraph_fill_rgba;
                        m_fill = true;
                    }
                    if merged.hyphenate.is_none() {
                        merged.hyphenate = p.hyphenate;
                    }
                    if !m_rtl && *has_rtl.get(&pid).unwrap_or(&false) {
                        merged.writing_direction_rtl = p.writing_direction_rtl;
                        m_rtl = true;
                    }
                    if merged.drop_cap_lines.is_none() {
                        merged.drop_cap_lines = p.drop_cap_lines;
                    }
                    if merged.keep_lines_together.is_none() {
                        merged.keep_lines_together = p.keep_lines_together;
                    }
                    if merged.widow_control.is_none() {
                        merged.widow_control = p.widow_control;
                    }
                    if merged.border_positions.is_none() {
                        merged.border_positions = p.border_positions;
                    }
                    if merged.rounded_corners.is_none() {
                        merged.rounded_corners = p.rounded_corners;
                    }
                    if merged.show_in_bookmarks_list.is_none() {
                        merged.show_in_bookmarks_list = p.show_in_bookmarks_list;
                    }
                }
                cur = parents.get(&pid).copied();
                hops += 1;
            }
            out.insert(id, merged);
        }
        Ok(out)
    }

    /// Decodes extended `TSWP.CharacterStylePropertiesArchive` properties with bounded parent inheritance.
    #[doc(hidden)]
    pub fn extended_character_styles(
        &mut self,
    ) -> Result<BTreeMap<ObjectId, ExtendedCharacterStyle>, ModelError> {
        let mut raw: BTreeMap<ObjectId, ExtendedCharacterStyle> = BTreeMap::new();
        let mut parents: BTreeMap<ObjectId, ObjectId> = BTreeMap::new();
        let mut explicit_cap: BTreeMap<ObjectId, bool> = BTreeMap::new();
        let mut clear_ul_color: BTreeMap<ObjectId, bool> = BTreeMap::new();
        let mut clear_st_color: BTreeMap<ObjectId, bool> = BTreeMap::new();
        let mut clear_bg: BTreeMap<ObjectId, bool> = BTreeMap::new();
        let scan_comps = self.style_scan_component_keys()?;
        for comp in scan_comps {
            let Some(slot) = self.package.iwa_components.get_mut(&comp) else {
                continue;
            };
            for obj in slot.ensure_decoded()? {
                if !matches!(obj.primary_type(), Some(MSG_CHAR_STYLE | MSG_PARA_STYLE))
                    || raw.contains_key(&obj.id)
                {
                    continue;
                }
                let Some(msg) = obj.primary_message() else {
                    continue;
                };
                if let Some(sup_b) = msg.get_bytes(1) {
                    if let Ok(sup) = RawMessage::decode(sup_b) {
                        if let Some(pid) = sup.get_bytes(3).and_then(|b| decode_reference(b).ok()) {
                            parents.insert(obj.id, pid);
                        }
                    }
                }
                let props = match msg.get_bytes(11) {
                    Some(b) => RawMessage::decode(b)?,
                    None => RawMessage::default(),
                };
                let tracking = props.get_f32(27).filter(|v| v.is_finite());
                let baseline_shift_pt = props.get_f32(14).filter(|v| v.is_finite());
                let cap_raw = props.get_varint(13);
                if cap_raw.is_some() {
                    explicit_cap.insert(obj.id, true);
                }
                let capitalization = cap_raw
                    .map(TextCapitalization::from_u64)
                    .unwrap_or(TextCapitalization::None);
                let ligatures = props.get_varint(16).map(|v| v as u32);
                let underline_color = props
                    .get_bytes(29)
                    .filter(|b| !b.is_empty())
                    .and_then(|b| RgbaColor::from_tsp_color_bytes(b).ok());
                let strikethrough_color = props
                    .get_bytes(23)
                    .filter(|b| !b.is_empty())
                    .and_then(|b| RgbaColor::from_tsp_color_bytes(b).ok());
                let background_fill_rgba = props
                    .get_bytes(26)
                    .filter(|b| !b.is_empty())
                    .and_then(|b| RgbaColor::from_tsp_color_bytes(b).ok());
                if props.get_bool(28) == Some(true) && underline_color.is_none() {
                    clear_ul_color.insert(obj.id, true);
                }
                if props.get_bool(22) == Some(true) && strikethrough_color.is_none() {
                    clear_st_color.insert(obj.id, true);
                }
                if props.get_bool(25) == Some(true) && background_fill_rgba.is_none() {
                    clear_bg.insert(obj.id, true);
                }
                let (pill_inset_h_pt, pill_inset_v_pt) = if background_fill_rgba
                    .is_some_and(|c| !(c.r >= 250 && c.g >= 250 && c.b >= 250))
                {
                    (1.5, 1.0)
                } else {
                    (0.0, 0.0)
                };
                raw.insert(
                    obj.id,
                    ExtendedCharacterStyle {
                        id: obj.id,
                        tracking,
                        baseline_shift_pt,
                        capitalization,
                        ligatures,
                        underline_color,
                        strikethrough_color,
                        background_fill_rgba,
                        pill_inset_h_pt,
                        pill_inset_v_pt,
                    },
                );
            }
        }
        let max_hops = SecurityBudget::strict_default().max_idref_hops();
        let mut out = BTreeMap::new();
        for (&id, base) in &raw {
            let mut merged = base.clone();
            let mut has_cap = *explicit_cap.get(&id).unwrap_or(&false);
            let mut stop_ul_color = *clear_ul_color.get(&id).unwrap_or(&false);
            let mut stop_st_color = *clear_st_color.get(&id).unwrap_or(&false);
            let mut stop_bg = *clear_bg.get(&id).unwrap_or(&false);
            let mut cur = parents.get(&id).copied();
            let mut hops = 0usize;
            let mut visited = BTreeSet::new();
            visited.insert(id);
            while let Some(pid) = cur {
                if hops >= max_hops || !visited.insert(pid) {
                    break;
                }
                if let Some(p) = raw.get(&pid) {
                    if merged.tracking.is_none() {
                        merged.tracking = p.tracking;
                    }
                    if merged.baseline_shift_pt.is_none() {
                        merged.baseline_shift_pt = p.baseline_shift_pt;
                    }
                    if !has_cap && *explicit_cap.get(&pid).unwrap_or(&false) {
                        merged.capitalization = p.capitalization;
                        has_cap = true;
                    }
                    if merged.ligatures.is_none() {
                        merged.ligatures = p.ligatures;
                    }
                    if !stop_ul_color && merged.underline_color.is_none() {
                        if p.underline_color.is_some() {
                            merged.underline_color = p.underline_color;
                        } else if *clear_ul_color.get(&pid).unwrap_or(&false) {
                            stop_ul_color = true;
                        }
                    }
                    if !stop_st_color && merged.strikethrough_color.is_none() {
                        if p.strikethrough_color.is_some() {
                            merged.strikethrough_color = p.strikethrough_color;
                        } else if *clear_st_color.get(&pid).unwrap_or(&false) {
                            stop_st_color = true;
                        }
                    }
                    if !stop_bg && merged.background_fill_rgba.is_none() {
                        if p.background_fill_rgba.is_some() {
                            merged.background_fill_rgba = p.background_fill_rgba;
                            if merged.pill_inset_h_pt == 0.0 {
                                merged.pill_inset_h_pt = p.pill_inset_h_pt;
                                merged.pill_inset_v_pt = p.pill_inset_v_pt;
                            }
                        } else if *clear_bg.get(&pid).unwrap_or(&false) {
                            stop_bg = true;
                        }
                    }
                }
                cur = parents.get(&pid).copied();
                hops += 1;
            }
            out.insert(id, merged);
        }
        Ok(out)
    }
}

/// Decoded native `TSWP.DropCapStyleArchive` (`10024`) style summary.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct DropCapStyleSummary {
    pub id: ObjectId,
    pub name: String,
    pub identifier: String,
    pub parent: Option<ObjectId>,
    pub drop_cap_type: u32,
    pub number_of_lines: Option<u32>,
    pub number_of_characters: Option<u32>,
    pub number_of_raised_lines: Option<u32>,
    pub wrap_type: u32,
    pub padding_pt: Option<f32>,
    pub character_scale: Option<f32>,
    pub outdent: Option<bool>,
    pub corner_radius_pt: Option<f32>,
    pub background_fill_rgba: Option<RgbaColor>,
    pub font_family: Option<String>,
    pub font_color_rgba: Option<RgbaColor>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub shape_enabled: bool,
    pub outdent_fraction: Option<f64>,
    pub border_stroke_rgba: Option<RgbaColor>,
    pub border_stroke_width_pt: Option<f32>,
}

impl Default for DropCapStyleSummary {
    fn default() -> Self {
        Self {
            id: ObjectId(0),
            name: String::new(),
            identifier: String::new(),
            parent: None,
            drop_cap_type: 0,
            number_of_lines: None,
            number_of_characters: None,
            number_of_raised_lines: None,
            wrap_type: 0,
            padding_pt: None,
            character_scale: None,
            outdent: None,
            corner_radius_pt: None,
            background_fill_rgba: None,
            font_family: None,
            font_color_rgba: None,
            bold: None,
            italic: None,
            shape_enabled: false,
            outdent_fraction: None,
            border_stroke_rgba: None,
            border_stroke_width_pt: None,
        }
    }
}

/// Decoded `TSWP.LineSpacingArchive` mode and amount.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LineSpacingMode {
    Multiple(f32),
    ExactPt(f32),
    AtLeastPt(f32),
    MaximumPt(f32),
    BetweenPt(f32),
}

/// Alignment of a `TSWP.TabArchive` tab stop.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TabStopAlignment {
    #[default]
    Left,
    Center,
    Right,
    Decimal,
}

impl TabStopAlignment {
    /// Decodes a `TSWP.TabArchive.alignment` enum value.
    pub const fn from_u64(v: u64) -> Self {
        match v {
            1 => Self::Center,
            2 => Self::Right,
            3 => Self::Decimal,
            _ => Self::Left,
        }
    }
}

/// Single decoded tab stop from `TSWP.TabsArchive`.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct TabStopSpec {
    pub position_pt: f32,
    pub alignment: TabStopAlignment,
    pub leader: String,
}

/// Text capitalization mode from `TSWP.CharacterStylePropertiesArchive.capitalization`.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextCapitalization {
    #[default]
    None,
    AllCaps,
    SmallCaps,
    Title,
}

impl TextCapitalization {
    /// Decodes a `TSWP.CharacterStylePropertiesArchive.capitalization` enum value.
    pub const fn from_u64(v: u64) -> Self {
        match v {
            1 => Self::AllCaps,
            2 => Self::SmallCaps,
            3 => Self::Title,
            _ => Self::None,
        }
    }
}

/// Additive extended paragraph style properties (`LineSpacingMode`, tabs, right indent, fill, RTL, drop cap).
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct ExtendedParagraphStyle {
    pub id: ObjectId,
    pub line_spacing: Option<LineSpacingMode>,
    pub baseline_rule: Option<f32>,
    pub right_indent_pt: f32,
    pub tabs: Vec<TabStopSpec>,
    pub default_tab_stops_pt: f32,
    pub paragraph_fill_rgba: Option<RgbaColor>,
    pub hyphenate: Option<bool>,
    pub writing_direction_rtl: bool,
    pub drop_cap_lines: Option<u32>,
    pub keep_lines_together: Option<bool>,
    pub widow_control: Option<bool>,
    pub border_positions: Option<u32>,
    pub rounded_corners: Option<bool>,
    pub show_in_bookmarks_list: Option<bool>,
}

impl Default for ExtendedParagraphStyle {
    fn default() -> Self {
        Self {
            id: ObjectId(0),
            line_spacing: None,
            baseline_rule: None,
            right_indent_pt: 0.0,
            tabs: Vec::new(),
            default_tab_stops_pt: 36.0,
            paragraph_fill_rgba: None,
            hyphenate: None,
            writing_direction_rtl: false,
            drop_cap_lines: None,
            keep_lines_together: None,
            widow_control: None,
            border_positions: None,
            rounded_corners: None,
            show_in_bookmarks_list: None,
        }
    }
}

/// Additive extended character style properties (tracking, baseline shift, capitalization, ligatures, colors, pill insets).
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct ExtendedCharacterStyle {
    pub id: ObjectId,
    pub tracking: Option<f32>,
    pub baseline_shift_pt: Option<f32>,
    pub capitalization: TextCapitalization,
    pub ligatures: Option<u32>,
    pub underline_color: Option<RgbaColor>,
    pub strikethrough_color: Option<RgbaColor>,
    pub background_fill_rgba: Option<RgbaColor>,
    pub pill_inset_h_pt: f32,
    pub pill_inset_v_pt: f32,
}

impl Default for ExtendedCharacterStyle {
    fn default() -> Self {
        Self {
            id: ObjectId(0),
            tracking: None,
            baseline_shift_pt: None,
            capitalization: TextCapitalization::None,
            ligatures: None,
            underline_color: None,
            strikethrough_color: None,
            background_fill_rgba: None,
            pill_inset_h_pt: 0.0,
            pill_inset_v_pt: 0.0,
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn build_paragraph_style_full(
    id: ObjectId,
    stylesheet_id: ObjectId,
    name: &str,
    identifier: &str,
    parent: Option<ObjectId>,
    is_variation: bool,
    alignment: TextAlignment,
    keep_with_next: bool,
    page_break_before: bool,
    is_callout: bool,
    first_line_indent_pt: f32,
    left_indent_pt: f32,
    space_before_pt: f32,
    space_after_pt: f32,
    font_size_pt: f32,
    bold_heading: bool,
) -> ArchiveObject {
    build_paragraph_style_rich(
        id,
        stylesheet_id,
        name,
        identifier,
        parent,
        is_variation,
        alignment,
        keep_with_next,
        page_break_before,
        is_callout,
        first_line_indent_pt,
        left_indent_pt,
        space_before_pt,
        space_after_pt,
        font_size_pt,
        bold_heading,
        false,
        None,
        None,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn build_paragraph_style_rich(
    id: ObjectId,
    stylesheet_id: ObjectId,
    name: &str,
    identifier: &str,
    parent: Option<ObjectId>,
    is_variation: bool,
    alignment: TextAlignment,
    keep_with_next: bool,
    page_break_before: bool,
    is_callout: bool,
    first_line_indent_pt: f32,
    left_indent_pt: f32,
    space_before_pt: f32,
    space_after_pt: f32,
    font_size_pt: f32,
    bold_heading: bool,
    italic: bool,
    font_family: Option<&str>,
    text_color: Option<RgbaColor>,
    line_spacing_multiple: Option<f32>,
) -> ArchiveObject {
    let mut style_super = RawMessage::default();
    if !name.is_empty() {
        style_super.set_str(1, name);
    }
    if !identifier.is_empty() {
        style_super.set_str(2, identifier);
    }
    if let Some(pid) = parent {
        style_super.set_bytes(3, encode_reference(pid));
    }
    if is_variation {
        style_super.set_bool(4, true);
    }
    style_super.set_bytes(5, encode_reference(stylesheet_id));

    let mut char_props = RawMessage::default();
    if bold_heading {
        char_props.set_bool(1, true);
    }
    if italic {
        char_props.set_bool(2, true);
    }
    char_props.set_f32(3, font_size_pt);
    if let Some(fam) = font_family {
        if !fam.is_empty() {
            char_props.set_str(5, fam);
        }
    }
    if let Some(col) = text_color {
        char_props.set_bytes(7, col.to_tsp_color_bytes());
    }

    let mut para_props = RawMessage::default();
    para_props.set_varint(1, alignment as u64);
    if is_callout {
        para_props.set_bytes(6, RgbaColor::CALLOUT_BG.to_tsp_color_bytes());
        para_props.set_varint(15, 4);
        let mut rule_off = RawMessage::default();
        rule_off.set_f32(1, -5.0);
        rule_off.set_f32(2, -5.0);
        para_props.set_bytes(17, rule_off.encode());
        para_props.set_f32(19, 10.0);
        let mut pat = RawMessage::default();
        pat.set_varint(1, 1);
        pat.set_f32(2, 0.0);
        let mut stroke = RawMessage::default();
        stroke.set_bytes(1, RgbaColor::ACCENT_BLUE.to_tsp_color_bytes());
        stroke.set_f32(2, 1.0);
        stroke.set_varint(3, 0);
        stroke.set_varint(4, 0);
        stroke.set_f32(5, 4.0);
        stroke.set_bytes(6, pat.encode());
        para_props.set_bytes(32, stroke.encode());
    }
    if first_line_indent_pt != 0.0 {
        para_props.set_f32(7, first_line_indent_pt);
    }
    para_props.set_bool(10, keep_with_next);
    if left_indent_pt != 0.0 {
        para_props.set_f32(11, left_indent_pt);
    }
    if page_break_before {
        para_props.set_bool(14, true);
    }
    if let Some(ls) = line_spacing_multiple {
        if ls > 0.25 && ls < 6.0 {
            let mut ls_msg = RawMessage::default();
            ls_msg.set_varint(1, 0);
            ls_msg.set_f32(2, ls);
            para_props.set_bytes(13, ls_msg.encode());
        }
    }
    para_props.set_f32(20, space_after_pt);
    if space_before_pt != 0.0 {
        para_props.set_f32(21, space_before_pt);
    }
    para_props.set_bool(26, true);

    let override_count = (char_props.fields.len() + para_props.fields.len()).max(1) as u64;
    let mut para_style = RawMessage::default();
    para_style.set_bytes(1, style_super.encode());
    para_style.set_varint(10, override_count);
    para_style.set_bytes(11, char_props.encode());
    para_style.set_bytes(12, para_props.encode());

    let mut obj = ArchiveObject::new_single(id, MSG_PARA_STYLE, vec![1, 0, 5], para_style);
    let mut refs = vec![stylesheet_id];
    if let Some(pid) = parent {
        refs.push(pid);
    }
    obj.set_object_references(refs);
    obj
}

#[cfg(test)]
mod wave2_style_tests {
    use super::*;

    fn encode_rgb_tsp_color(r: f32, g: f32, b: f32, a: f32) -> Vec<u8> {
        let mut c = RawMessage::default();
        c.set_varint(1, 1);
        c.set_f32(3, r);
        c.set_f32(4, g);
        c.set_f32(5, b);
        c.set_f32(6, a);
        c.encode()
    }

    #[test]
    fn drop_cap_10024_f11_f12_shape_fill_stroke_and_outdent() {
        let mut doc = PagesDocument::new_blank_korean_a4("Quality drop cap text.").unwrap();
        let dc_parent_id = doc.allocate_object_id().unwrap();
        let dc_child_id = doc.allocate_object_id().unwrap();

        let mut p_sup = RawMessage::default();
        p_sup.set_str(1, "BaseDropCap");
        let mut p_f11 = RawMessage::default();
        p_f11.set_bool(1, true);
        p_f11.set_bool(2, true);
        let mut text_fill = RawMessage::default();
        text_fill.set_bytes(1, encode_rgb_tsp_color(0.2, 0.4, 0.8, 1.0));
        p_f11.set_bytes(46, text_fill.encode());

        let mut p_dc = RawMessage::default();
        p_dc.set_varint(1, 1);
        p_dc.set_varint(2, 3);
        p_dc.set_bool(7, true);
        p_dc.set_varint(10, 1);
        p_dc.set_f64(11, 0.25);
        p_dc.set_f64(12, 5.0);
        p_dc.set_f64(13, 3.0);
        p_dc.set_f64(14, 1.0);

        let mut shape_stroke = RawMessage::default();
        shape_stroke.set_bytes(1, encode_rgb_tsp_color(0.1, 0.2, 0.3, 1.0));
        shape_stroke.set_f32(2, 1.5);

        let mut shape_fill = RawMessage::default();
        shape_fill.set_bytes(1, encode_rgb_tsp_color(0.9, 0.85, 0.7, 1.0));

        let mut p_f12 = RawMessage::default();
        p_f12.set_bytes(1, p_dc.encode());
        p_f12.set_bytes(3, shape_stroke.encode());
        p_f12.set_bytes(5, shape_fill.encode());

        let mut p_msg = RawMessage::default();
        p_msg.set_bytes(1, p_sup.encode());
        p_msg.set_bytes(11, p_f11.encode());
        p_msg.set_bytes(12, p_f12.encode());
        doc.upsert_stylesheet_style(ArchiveObject::new_single(
            dc_parent_id,
            10_024,
            vec![1, 0, 5],
            p_msg,
        ))
        .unwrap();

        let mut c_sup = RawMessage::default();
        c_sup.set_str(1, "ChildDropCap");
        c_sup.set_bytes(3, encode_reference(dc_parent_id));
        let mut c_msg = RawMessage::default();
        c_msg.set_bytes(1, c_sup.encode());
        doc.upsert_stylesheet_style(ArchiveObject::new_single(
            dc_child_id,
            10_024,
            vec![1, 0, 5],
            c_msg,
        ))
        .unwrap();

        let dcs = doc.drop_cap_styles().unwrap();
        let child = dcs.get(&dc_child_id).expect("inherited drop cap");
        assert_eq!(child.bold, Some(true));
        assert_eq!(child.italic, Some(true));
        assert!(child.shape_enabled);
        assert_eq!(child.font_family, None);
        assert!(child.font_color_rgba.is_some());
        assert!(child.background_fill_rgba.is_some());
        assert!(child.border_stroke_rgba.is_some());
        assert_eq!(child.border_stroke_width_pt, Some(1.5));
        assert_eq!(child.outdent, Some(true));
        assert!((child.outdent_fraction.unwrap_or(0.0) - 0.25).abs() < 1e-6);

        let bad_para_id = doc.allocate_object_id().unwrap();
        let mut bad_cp = RawMessage::default();
        bad_cp.set_bytes(43, encode_reference(dc_parent_id));
        let mut bad_msg = RawMessage::default();
        bad_msg.set_bytes(11, bad_cp.encode());
        doc.upsert_stylesheet_style(ArchiveObject::new_single(
            bad_para_id,
            MSG_PARA_STYLE,
            vec![1, 0, 5],
            bad_msg,
        ))
        .unwrap();

        let good_para_id = doc.allocate_object_id().unwrap();
        let mut good_pp = RawMessage::default();
        good_pp.set_bytes(43, encode_reference(dc_parent_id));
        let mut good_msg = RawMessage::default();
        good_msg.set_bytes(12, good_pp.encode());
        doc.upsert_stylesheet_style(ArchiveObject::new_single(
            good_para_id,
            MSG_PARA_STYLE,
            vec![1, 0, 5],
            good_msg,
        ))
        .unwrap();

        let pdcs = doc.paragraph_drop_cap_styles().unwrap();
        assert!(!pdcs.contains_key(&bad_para_id));
        assert!(pdcs.contains_key(&good_para_id));
    }

    #[test]
    fn line_spacing_modes_and_paragraph_props_f9_f26_f38_f45_f46() {
        let mut doc = PagesDocument::new_blank_korean_a4("Paragraph props test.").unwrap();
        let modes = [
            (0u64, 1.25f32, LineSpacingMode::Multiple(1.25)),
            (1u64, 16.0f32, LineSpacingMode::AtLeastPt(16.0)),
            (2u64, 18.0f32, LineSpacingMode::ExactPt(18.0)),
            (3u64, 22.0f32, LineSpacingMode::MaximumPt(22.0)),
            (4u64, 4.0f32, LineSpacingMode::BetweenPt(4.0)),
        ];
        let mut ids = Vec::new();
        for (m, amt, _) in modes {
            let pid = doc.allocate_object_id().unwrap();
            let mut ls = RawMessage::default();
            ls.set_varint(1, m);
            ls.set_f32(2, amt);
            let mut pp = RawMessage::default();
            pp.set_bytes(13, ls.encode());
            if m == 0 {
                pp.set_varint(31, 2);
                pp.set_varint(38, 0);
            } else if m == 1 {
                pp.set_bool(9, true);
                pp.set_bool(26, false);
                pp.set_varint(38, 1);
                pp.set_varint(45, 3);
                pp.set_bool(46, true);
            }
            let mut msg = RawMessage::default();
            msg.set_bytes(12, pp.encode());
            doc.upsert_stylesheet_style(ArchiveObject::new_single(
                pid,
                MSG_PARA_STYLE,
                vec![1, 0, 5],
                msg,
            ))
            .unwrap();
            ids.push(pid);
        }

        let ext = doc.extended_paragraph_styles().unwrap();
        for (idx, (_, _, expected)) in modes.iter().enumerate() {
            let ep = ext.get(&ids[idx]).expect("decoded ext style");
            assert_eq!(ep.line_spacing, Some(*expected));
        }
        let ltr = ext.get(&ids[0]).expect("ltr style");
        assert!(!ltr.writing_direction_rtl);
        let rtl = ext.get(&ids[1]).expect("rtl style");
        assert!(rtl.writing_direction_rtl);
        assert_eq!(rtl.keep_lines_together, Some(true));
        assert_eq!(rtl.widow_control, Some(false));
        assert_eq!(rtl.border_positions, Some(3));
        assert_eq!(rtl.rounded_corners, Some(true));

        let pstyles = doc.paragraph_styles().unwrap();
        let exact_ps = pstyles
            .iter()
            .find(|s| s.id == ids[2])
            .expect("exact mode para style");
        assert_eq!(
            exact_ps.line_spacing_multiple, None,
            "non-multiple line spacing modes must not be clobbered to Some(1.0)"
        );
    }

    #[test]
    fn list_f11_tsd_fill_f46_null_clear_flags_and_extended_char_tags() {
        let mut doc = PagesDocument::new_blank_korean_a4("Style fidelity test.").unwrap();

        let num_list_id = doc.allocate_object_id().unwrap();
        let mut num_msg = RawMessage::default();
        num_msg.set_bytes(11, vec![3, 3, 3]);
        num_msg.set_varint(15, 0);
        doc.upsert_stylesheet_style(ArchiveObject::new_single(
            num_list_id,
            MSG_LIST_STYLE,
            vec![1, 0, 5],
            num_msg,
        ))
        .unwrap();

        let bullet_list_id = doc.allocate_object_id().unwrap();
        let mut bul_msg = RawMessage::default();
        bul_msg.set_varint(11, 2);
        doc.upsert_stylesheet_style(ArchiveObject::new_single(
            bullet_list_id,
            MSG_LIST_STYLE,
            vec![1, 0, 5],
            bul_msg,
        ))
        .unwrap();

        let none_list_id = doc.allocate_object_id().unwrap();
        let mut none_msg = RawMessage::default();
        none_msg.set_varint(11, 0);
        doc.upsert_stylesheet_style(ArchiveObject::new_single(
            none_list_id,
            MSG_LIST_STYLE,
            vec![1, 0, 5],
            none_msg,
        ))
        .unwrap();

        let lists = doc.list_styles().unwrap();
        assert_eq!(lists.get(&num_list_id), Some(&ListKind::Numbered));
        assert_eq!(lists.get(&bullet_list_id), Some(&ListKind::Bullet));
        assert_eq!(lists.get(&none_list_id), Some(&ListKind::None));

        let parent_cs_id = doc.allocate_object_id().unwrap();
        let mut p_cprops = RawMessage::default();
        p_cprops.set_str(5, "HelveticaNeue");
        p_cprops.set_varint(11, 1);
        p_cprops.set_varint(12, 1);
        p_cprops.set_varint(10, 1);
        let mut p_fill = RawMessage::default();
        p_fill.set_bytes(1, encode_rgb_tsp_color(0.2, 0.5, 0.8, 1.0));
        p_cprops.set_bytes(46, p_fill.encode());
        p_cprops.set_bytes(26, encode_rgb_tsp_color(0.1, 0.1, 0.1, 1.0));
        p_cprops.set_f32(27, 0.02);
        p_cprops.set_f32(14, 1.5);
        p_cprops.set_varint(13, 2);
        p_cprops.set_varint(16, 1);
        p_cprops.set_bytes(29, encode_rgb_tsp_color(0.9, 0.1, 0.2, 1.0));
        p_cprops.set_bytes(23, encode_rgb_tsp_color(0.1, 0.8, 0.3, 1.0));
        let mut p_cmsg = RawMessage::default();
        p_cmsg.set_bytes(11, p_cprops.encode());
        doc.upsert_stylesheet_style(ArchiveObject::new_single(
            parent_cs_id,
            MSG_CHAR_STYLE,
            vec![1, 0, 5],
            p_cmsg,
        ))
        .unwrap();

        let child_cs_id = doc.allocate_object_id().unwrap();
        let mut c_sup = RawMessage::default();
        c_sup.set_bytes(3, encode_reference(parent_cs_id));
        let mut c_cprops = RawMessage::default();
        c_cprops.set_varint(11, 0);
        c_cprops.set_varint(12, 0);
        c_cprops.set_varint(10, 0);
        c_cprops.set_bool(6, true);
        c_cprops.set_bool(25, true);
        c_cprops.set_bool(4, true);
        let mut c_cmsg = RawMessage::default();
        c_cmsg.set_bytes(1, c_sup.encode());
        c_cmsg.set_bytes(11, c_cprops.encode());
        doc.upsert_stylesheet_style(ArchiveObject::new_single(
            child_cs_id,
            MSG_CHAR_STYLE,
            vec![1, 0, 5],
            c_cmsg,
        ))
        .unwrap();

        let cstyles = doc.character_styles().unwrap();
        let pcs = cstyles.get(&parent_cs_id).expect("parent char style");
        assert!(pcs.underline && pcs.strikethru && pcs.superscript);
        assert!(pcs.color.is_some());
        assert!(pcs.background_color.is_some());
        let ccs = cstyles.get(&child_cs_id).expect("child char style");
        assert!(!ccs.underline, "explicit f11=0 must clear parent underline");
        assert!(
            !ccs.strikethru,
            "explicit f12=0 must clear parent strikethru"
        );
        assert!(
            !ccs.superscript && !ccs.subscript,
            "explicit f10=0 must clear parent superscript"
        );
        assert_eq!(ccs.color, None, "explicit f6 color_null must block inherit");
        assert_eq!(
            ccs.background_color, None,
            "explicit f25 bg_null must block inherit"
        );
        assert_eq!(
            ccs.font_family, None,
            "explicit f4 font_name_null must block inherit"
        );

        let ext_cs = doc.extended_character_styles().unwrap();
        let epcs = ext_cs.get(&parent_cs_id).expect("ext parent char style");
        assert!((epcs.tracking.unwrap_or(0.0) - 0.02).abs() < 1e-6);
        assert!((epcs.baseline_shift_pt.unwrap_or(0.0) - 1.5).abs() < 1e-6);
        assert_eq!(epcs.capitalization, TextCapitalization::SmallCaps);
        assert_eq!(epcs.ligatures, Some(1));
        assert!(epcs.underline_color.is_some());
        assert!(epcs.strikethrough_color.is_some());
    }

    #[test]
    fn paragraph_style_decodes_char_props_writing_direction_and_survives_malformed_f11() {
        let mut doc = PagesDocument::new_blank_korean_a4("rtl test").unwrap();
        let rtl_id = ObjectId(9201);
        let ltr_id = ObjectId(9202);
        let bad_id = ObjectId(9203);

        let mut make_pstyle = |id: ObjectId, f11_bytes: Vec<u8>| {
            let mut pmsg = RawMessage::default();
            let mut sup = RawMessage::default();
            sup.set_str(1, &format!("DirStyle{}", id.0));
            pmsg.set_bytes(1, sup.encode());
            pmsg.set_bytes(11, f11_bytes);
            pmsg.set_bytes(12, RawMessage::default().encode());
            doc.upsert_stylesheet_style(ArchiveObject::new_single(
                id,
                MSG_PARA_STYLE,
                vec![1, 0, 5],
                pmsg,
            ))
            .unwrap();
        };

        let mut cp_rtl = RawMessage::default();
        cp_rtl.set_varint(35, 1);
        make_pstyle(rtl_id, cp_rtl.encode());

        let mut cp_ltr = RawMessage::default();
        cp_ltr.set_varint(35, 0);
        make_pstyle(ltr_id, cp_ltr.encode());

        let mut cp_oob = RawMessage::default();
        cp_oob.set_varint(35, u64::MAX);
        make_pstyle(bad_id, cp_oob.encode());

        let exts = doc.extended_paragraph_styles().unwrap();
        assert!(
            exts.get(&rtl_id).is_some_and(|e| e.writing_direction_rtl),
            "f11.f35=1 must enable RTL writing direction"
        );
        assert!(
            exts.get(&ltr_id).is_some_and(|e| !e.writing_direction_rtl),
            "f11.f35=0 must keep LTR writing direction"
        );
        assert!(
            exts.get(&bad_id).is_some_and(|e| !e.writing_direction_rtl),
            "out-of-range f11.f35 varint must fail closed to LTR"
        );
    }
}
