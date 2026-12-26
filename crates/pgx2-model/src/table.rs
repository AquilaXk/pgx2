#![forbid(unsafe_code)]

use crate::{
    ModelError, MSG_DRAWABLE_ATTACHMENT, MSG_STORAGE, MSG_TABLE_DATA_LIST, MSG_TABLE_INFO,
    MSG_TABLE_MODEL, MSG_TABLE_RICH_PAYLOAD, MSG_TABLE_TILE,
};
use pgx2_calc::{CalcValue, CellCoord};
use pgx2_contracts::{BudgetViolation, SecurityBudget};
use pgx2_table::bnc_v5::decode_bnc_v1_cell_record;
use pgx2_table::{
    BncHorizAlign, BncV5Cursor, BncVertAlign, BorderLineStyle, BorderStroke, CellBorderBox,
    CellDataFormat, ConditionalFormatRuleSet, MergeCellRole, MergeRegion, PackedTableBncArchive,
    TableDataInterner, TableSheetModel, BNC_EMPTY_SLOT_SENTINEL, BNC_TILE_MAX_ROWS,
    BNC_TILE_OFFSET_BYTES,
};
use pgx2_wire::{
    decode_reference, encode_reference, ArchiveObject, ObjectId, RawMessage, WireError,
};
use std::collections::BTreeMap;

pub const MSG_TABLE_CELL_STYLE: u32 = 6004;
pub const MSG_TABLE_HEADER_BUCKET: u32 = 6006;
pub const MSG_TABLE_STROKE_LAYER: u32 = 6305;
pub const MSG_TABLE_STROKE_PRESET: u32 = 6306;

pub const TST_TILE_OFFSET_BYTES: usize = BNC_TILE_OFFSET_BYTES;
pub const TST_EMPTY_CELL_SENTINEL: u16 = BNC_EMPTY_SLOT_SENTINEL;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellAlign {
    Auto = 0,
    Center = 1,
    Right = 2,
}

impl CellAlign {
    pub fn from_bits(bits: u8) -> Self {
        match bits & 0x03 {
            1 => CellAlign::Center,
            2 => CellAlign::Right,
            _ => CellAlign::Auto,
        }
    }

    pub fn to_bnc_horiz(self) -> BncHorizAlign {
        match self {
            CellAlign::Auto => BncHorizAlign::Auto,
            CellAlign::Center => BncHorizAlign::Center,
            CellAlign::Right => BncHorizAlign::Right,
        }
    }

    pub fn from_bnc_horiz(h: BncHorizAlign) -> Self {
        match h {
            BncHorizAlign::Center => CellAlign::Center,
            BncHorizAlign::Right => CellAlign::Right,
            BncHorizAlign::Auto | BncHorizAlign::Left => CellAlign::Auto,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum CellValue {
    Empty,
    Text(String),
    Number(f64),
    Bool(bool),
}

impl CellValue {
    pub fn display_text(&self) -> String {
        match self {
            CellValue::Empty => String::new(),
            CellValue::Text(s) => s.clone(),
            CellValue::Number(n) => {
                if (n.fract()).abs() < 1e-9 {
                    format!("{:.0}", n)
                } else {
                    format!("{}", n)
                }
            }
            CellValue::Bool(b) => {
                if *b {
                    "TRUE".to_string()
                } else {
                    "FALSE".to_string()
                }
            }
        }
    }

    pub fn to_calc_value(&self) -> CalcValue {
        match self {
            CellValue::Empty => CalcValue::Empty,
            CellValue::Text(s) => CalcValue::Text(s.clone()),
            CellValue::Number(n) => CalcValue::number(*n),
            CellValue::Bool(b) => CalcValue::Bool(*b),
        }
    }

    pub fn from_calc_value(cv: &CalcValue) -> Self {
        match cv.scalar() {
            CalcValue::Empty => CellValue::Empty,
            CalcValue::Number(n) => CellValue::Number(n),
            CalcValue::Bool(b) => CellValue::Bool(b),
            CalcValue::Text(s) => CellValue::Text(s),
            other => CellValue::Text(other.display_text()),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TableCell {
    pub value: CellValue,
    pub align: CellAlign,
    pub row_span: u16,
    pub col_span: u16,
    pub bold: bool,
    pub shaded: bool,
}

impl Default for TableCell {
    fn default() -> Self {
        Self {
            value: CellValue::Empty,
            align: CellAlign::Auto,
            row_span: 1,
            col_span: 1,
            bold: false,
            shaded: false,
        }
    }
}

impl TableCell {
    pub fn text(s: &str) -> Self {
        Self {
            value: CellValue::Text(s.to_string()),
            ..Self::default()
        }
    }

    pub fn header(s: &str, align: CellAlign) -> Self {
        Self {
            value: CellValue::Text(s.to_string()),
            align,
            bold: true,
            shaded: true,
            ..Self::default()
        }
    }

    pub fn number(n: f64) -> Self {
        Self {
            value: CellValue::Number(n),
            align: CellAlign::Right,
            ..Self::default()
        }
    }
}

/// Decoded `TST.CellStylePropertiesArchive` fields (fill color, vertical alignment, and cell border strokes).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CellStyleProperties {
    pub fill_rgba: Option<u32>,
    pub vert_align: Option<BncVertAlign>,
    pub borders: CellBorderBox,
}

impl CellStyleProperties {
    /// Returns true when no fill, alignment, or border stroke is specified.
    pub fn is_empty(&self) -> bool {
        self.fill_rgba.is_none()
            && self.vert_align.is_none()
            && self.borders.top.is_none()
            && self.borders.right.is_none()
            && self.borders.bottom.is_none()
            && self.borders.left.is_none()
    }

    fn merge_override(&mut self, child: &Self) {
        if child.fill_rgba.is_some() {
            self.fill_rgba = child.fill_rgba;
        }
        if child.vert_align.is_some() {
            self.vert_align = child.vert_align;
        }
        if child.borders.top.is_some() {
            self.borders.top = child.borders.top;
        }
        if child.borders.right.is_some() {
            self.borders.right = child.borders.right;
        }
        if child.borders.bottom.is_some() {
            self.borders.bottom = child.borders.bottom;
        }
        if child.borders.left.is_some() {
            self.borders.left = child.borders.left;
        }
    }
}

const MAX_CELL_STYLE_INHERITANCE_DEPTH: usize = 8;
const MAX_CELL_STYLE_TABLE_ENTRIES: usize = 4_096;

#[inline]
fn pack_rgba_u32(c: crate::RgbaColor) -> u32 {
    ((c.r as u32) << 24) | ((c.g as u32) << 16) | ((c.b as u32) << 8) | (c.a as u32)
}

#[inline]
fn unpack_rgba_u32(rgba: u32) -> crate::RgbaColor {
    crate::RgbaColor {
        r: ((rgba >> 24) & 0xFF) as u8,
        g: ((rgba >> 16) & 0xFF) as u8,
        b: ((rgba >> 8) & 0xFF) as u8,
        a: (rgba & 0xFF) as u8,
    }
}

/// Decodes a `TSD.StrokeArchive` message into a [`BorderStroke`].
pub fn decode_tsd_stroke_archive(bytes: &[u8]) -> Option<BorderStroke> {
    let msg = RawMessage::decode(bytes).ok()?;
    let width_pt = msg.get_f32(2).unwrap_or(1.0);
    let color = msg
        .get_bytes(1)
        .and_then(|cb| crate::RgbaColor::from_tsp_color_bytes(cb).ok())
        .map(pack_rgba_u32)
        .unwrap_or(0x0000_00FF);

    let mut style = BorderLineStyle::Solid;
    if let Some(pat_bytes) = msg.get_bytes(6) {
        if let Ok(pat) = RawMessage::decode(pat_bytes) {
            match pat.get_varint(1) {
                Some(0) => return Some(BorderStroke::none()),
                Some(2) => {
                    let first_dash = pat.get_f32(4).unwrap_or_else(|| {
                        pat.get_bytes(4)
                            .and_then(|b| b.get(..4))
                            .map(|s| f32::from_le_bytes([s[0], s[1], s[2], s[3]]))
                            .unwrap_or(4.0)
                    });
                    style = if first_dash <= (width_pt.max(0.5) * 1.5) {
                        BorderLineStyle::Dotted
                    } else {
                        BorderLineStyle::Dashed
                    };
                }
                _ => style = BorderLineStyle::Solid,
            }
        }
    }

    if width_pt <= 0.0 || (color & 0xFF) == 0 {
        return Some(BorderStroke::none());
    }
    if style == BorderLineStyle::Solid && width_pt <= 0.35 {
        style = BorderLineStyle::Hairline;
    }
    Some(BorderStroke {
        style,
        width_pt,
        rgba: color,
    })
}

/// Encodes a [`BorderStroke`] into a `TSD.StrokeArchive` message.
pub fn encode_tsd_stroke_archive(stroke: BorderStroke) -> Vec<u8> {
    let mut msg = RawMessage::default();
    msg.set_bytes(1, unpack_rgba_u32(stroke.rgba).to_tsp_color_bytes());
    msg.set_f32(2, stroke.width_pt);

    let mut pat = RawMessage::default();
    match stroke.style {
        BorderLineStyle::None => {
            pat.set_varint(1, 0);
        }
        BorderLineStyle::Solid | BorderLineStyle::Hairline | BorderLineStyle::Double => {
            pat.set_varint(1, 1);
        }
        BorderLineStyle::Dashed => {
            pat.set_varint(1, 2);
            let mut dash = Vec::with_capacity(8);
            dash.extend_from_slice(&4.0f32.to_le_bytes());
            dash.extend_from_slice(&2.0f32.to_le_bytes());
            pat.set_bytes(4, dash);
        }
        BorderLineStyle::Dotted => {
            pat.set_varint(1, 2);
            let mut dash = Vec::with_capacity(8);
            dash.extend_from_slice(&1.0f32.to_le_bytes());
            dash.extend_from_slice(&1.0f32.to_le_bytes());
            pat.set_bytes(4, dash);
        }
    }
    msg.set_bytes(6, pat.encode());
    msg.encode()
}

/// Decodes a single `TST.CellStylePropertiesArchive` wire message.
pub fn decode_cell_style_properties_message(props: &RawMessage) -> CellStyleProperties {
    let fill_rgba = props
        .get_bytes(1)
        .and_then(|fb| RawMessage::decode(fb).ok())
        .and_then(|fill| fill.get_bytes(1).map(|b| b.to_vec()))
        .and_then(|cb| crate::RgbaColor::from_tsp_color_bytes(&cb).ok())
        .filter(|c| c.a > 0)
        .map(pack_rgba_u32);

    let vert_align = props.get_varint(3).map(|v| match v {
        0 => BncVertAlign::Top,
        2 => BncVertAlign::Bottom,
        _ => BncVertAlign::Middle,
    });

    let borders = CellBorderBox {
        top: props.get_bytes(5).and_then(decode_tsd_stroke_archive),
        right: props.get_bytes(6).and_then(decode_tsd_stroke_archive),
        bottom: props.get_bytes(7).and_then(decode_tsd_stroke_archive),
        left: props.get_bytes(8).and_then(decode_tsd_stroke_archive),
    };

    CellStyleProperties {
        fill_rgba,
        vert_align,
        borders,
    }
}

/// Encodes [`CellStyleProperties`] into a `TST.CellStylePropertiesArchive` wire message.
pub fn encode_cell_style_properties_archive(props: &CellStyleProperties) -> RawMessage {
    let mut msg = RawMessage::default();
    if let Some(rgba) = props.fill_rgba {
        let mut fill = RawMessage::default();
        fill.set_bytes(1, unpack_rgba_u32(rgba).to_tsp_color_bytes());
        msg.set_bytes(1, fill.encode());
    }
    if let Some(va) = props.vert_align {
        let code = match va {
            BncVertAlign::Top => 0u64,
            BncVertAlign::Middle => 1u64,
            BncVertAlign::Bottom => 2u64,
        };
        msg.set_varint(3, code);
    }
    if let Some(st) = props.borders.top {
        msg.set_bytes(5, encode_tsd_stroke_archive(st));
    }
    if let Some(st) = props.borders.right {
        msg.set_bytes(6, encode_tsd_stroke_archive(st));
    }
    if let Some(st) = props.borders.bottom {
        msg.set_bytes(7, encode_tsd_stroke_archive(st));
    }
    if let Some(st) = props.borders.left {
        msg.set_bytes(8, encode_tsd_stroke_archive(st));
    }
    msg
}

/// Decodes a `TST.CellStyleArchive` (6004) with bounded parent-style inheritance.
pub fn decode_cell_style_properties_archive(
    style_id: ObjectId,
    all_objs: &BTreeMap<ObjectId, &ArchiveObject>,
) -> Option<CellStyleProperties> {
    let mut chain: Vec<CellStyleProperties> = Vec::new();
    let mut visited: Vec<ObjectId> = Vec::new();
    let mut cur_id = style_id;

    for _ in 0..MAX_CELL_STYLE_INHERITANCE_DEPTH {
        if visited.contains(&cur_id) {
            break;
        }
        visited.push(cur_id);
        let Some(msg) = all_objs.get(&cur_id).and_then(|o| o.primary_message()) else {
            break;
        };
        if let Some(props_bytes) = msg.get_bytes(11) {
            if let Ok(props_msg) = RawMessage::decode(props_bytes) {
                chain.push(decode_cell_style_properties_message(&props_msg));
            }
        }
        let next_parent = msg
            .get_bytes(1)
            .and_then(|b| RawMessage::decode(b).ok())
            .and_then(|sup| sup.get_bytes(3).map(|x| x.to_vec()))
            .and_then(|pb| decode_reference(&pb).ok());
        match next_parent {
            Some(pid) => cur_id = pid,
            None => break,
        }
    }

    if chain.is_empty() {
        return None;
    }
    let mut resolved = CellStyleProperties::default();
    for layer in chain.iter().rev() {
        resolved.merge_override(layer);
    }
    if resolved.is_empty() {
        None
    } else {
        Some(resolved)
    }
}

fn decode_style_table_cell_props(
    ds_msg: &RawMessage,
    all_objs: &BTreeMap<ObjectId, &ArchiveObject>,
) -> BTreeMap<u32, CellStyleProperties> {
    let mut out = BTreeMap::new();
    let Some(style_list_id) = ds_msg.get_bytes(5).and_then(|b| decode_reference(b).ok()) else {
        return out;
    };
    let Some(list_msg) = all_objs
        .get(&style_list_id)
        .and_then(|o| o.primary_message())
    else {
        return out;
    };
    for ent_b in list_msg
        .get_all_bytes(3)
        .into_iter()
        .take(MAX_CELL_STYLE_TABLE_ENTRIES)
    {
        let Ok(ent) = RawMessage::decode(ent_b) else {
            continue;
        };
        let Some(key) = ent.get_varint(1).map(|v| v as u32) else {
            continue;
        };
        let Some(style_id) = ent.get_bytes(4).and_then(|b| decode_reference(b).ok()) else {
            continue;
        };
        if let Some(props) = decode_cell_style_properties_archive(style_id, all_objs) {
            out.insert(key, props);
        }
    }
    out
}

fn merge_border_box_missing(dst: &mut CellBorderBox, fallback: &CellBorderBox) {
    if dst.top.is_none() {
        dst.top = fallback.top;
    }
    if dst.right.is_none() {
        dst.right = fallback.right;
    }
    if dst.bottom.is_none() {
        dst.bottom = fallback.bottom;
    }
    if dst.left.is_none() {
        dst.left = fallback.left;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TableRichCellStyle {
    pub vert_align: BncVertAlign,
    pub italic: bool,
    pub bg_rgba: Option<u32>,
    pub fg_rgba: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct TableRichMetadata {
    pub header_cols: u32,
    pub footer_rows: u32,
    pub freeze_header_cols: bool,
    pub row_heights_pt: Vec<f32>,
    pub formulas: BTreeMap<(u32, u32), String>,
    pub formats: BTreeMap<(u32, u32), CellDataFormat>,
    pub cond_rules: BTreeMap<(u32, u32), ConditionalFormatRuleSet>,
    pub borders: BTreeMap<(u32, u32), CellBorderBox>,
    pub rich_styles: BTreeMap<(u32, u32), TableRichCellStyle>,
    pub typed_values: BTreeMap<(u32, u32), CalcValue>,
    pub hidden_rows: Vec<u32>,
    pub extra_tile_ids: Vec<ObjectId>,
    pub floating_pos_pt: Option<(u32, f32, f32)>,
    pub legacy_style: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PagesTable {
    pub attachment_id: ObjectId,
    pub table_info_id: ObjectId,
    pub table_model_id: ObjectId,
    pub tile_id: ObjectId,
    pub string_table_id: ObjectId,
    pub anchor_utf16: u32,
    pub name: String,
    pub rows: u32,
    pub cols: u32,
    pub header_rows: u32,
    pub repeat_header_rows: bool,
    pub col_widths_pt: Vec<f32>,
    pub default_row_height_pt: f32,
    pub cells: BTreeMap<(u32, u32), TableCell>,
    pub ext: TableRichMetadata,
}

impl PagesTable {
    pub fn get_cell(&self, row: u32, col: u32) -> TableCell {
        self.cells.get(&(row, col)).cloned().unwrap_or_default()
    }

    pub fn set_cell(&mut self, row: u32, col: u32, cell: TableCell) {
        if row < self.rows && col < self.cols {
            let cv = cell.value.to_calc_value();
            if matches!(cv, CalcValue::Empty) {
                self.ext.typed_values.remove(&(row, col));
            } else {
                self.ext.typed_values.insert((row, col), cv);
            }
            self.cells.insert((row, col), cell);
        }
    }

    pub fn set_formula(&mut self, row: u32, col: u32, formula: &str) {
        if row < self.rows && col < self.cols {
            let norm = if formula.trim_start().starts_with('=') {
                formula.trim().to_string()
            } else {
                format!("={}", formula.trim())
            };
            self.ext.formulas.insert((row, col), norm);
            self.cells.entry((row, col)).or_default();
        }
    }

    pub fn get_formula(&self, row: u32, col: u32) -> Option<&str> {
        self.ext.formulas.get(&(row, col)).map(|s| s.as_str())
    }

    pub fn set_data_format(&mut self, row: u32, col: u32, fmt: CellDataFormat) {
        if row < self.rows && col < self.cols {
            self.ext.formats.insert((row, col), fmt);
        }
    }

    pub fn set_conditional_rules(&mut self, row: u32, col: u32, rules: ConditionalFormatRuleSet) {
        if row < self.rows && col < self.cols {
            self.ext.cond_rules.insert((row, col), rules);
        }
    }

    pub fn set_cell_borders(&mut self, row: u32, col: u32, borders: CellBorderBox) {
        if row < self.rows && col < self.cols {
            self.ext.borders.insert((row, col), borders);
        }
    }

    pub fn set_merge_span(&mut self, row: u32, col: u32, row_span: u16, col_span: u16) {
        if row < self.rows && col < self.cols {
            let entry = self.cells.entry((row, col)).or_default();
            entry.row_span = row_span.max(1);
            entry.col_span = col_span.max(1);
        }
    }

    pub fn to_sheet_model(
        &self,
        budget: &SecurityBudget,
    ) -> Result<TableSheetModel, BudgetViolation> {
        budget.validate()?;
        let mut sheet = TableSheetModel::new(&self.name, self.rows, self.cols, budget)?;
        sheet.configure_headers_footers(
            self.header_rows,
            self.ext.header_cols,
            self.ext.footer_rows,
            self.repeat_header_rows,
            self.ext.freeze_header_cols,
        );
        if self.col_widths_pt.len() == (self.cols as usize) {
            sheet.col_widths_pt = self.col_widths_pt.clone();
        } else {
            for (i, &w) in self.col_widths_pt.iter().enumerate() {
                if i < sheet.col_widths_pt.len() {
                    sheet.col_widths_pt[i] = w;
                }
            }
        }
        if self.ext.row_heights_pt.len() == (self.rows as usize) {
            sheet.row_heights_pt = self.ext.row_heights_pt.clone();
        } else {
            sheet.row_heights_pt = vec![self.default_row_height_pt.max(14.0); self.rows as usize];
            for (i, &h) in self.ext.row_heights_pt.iter().enumerate() {
                if i < sheet.row_heights_pt.len() {
                    sheet.row_heights_pt[i] = h;
                }
            }
        }

        for (&(r, c), cell) in &self.cells {
            let coord = CellCoord::new(r, c);
            let cv = self
                .ext
                .typed_values
                .get(&(r, c))
                .cloned()
                .unwrap_or_else(|| cell.value.to_calc_value());
            sheet.set_cell_value(coord, cv);
            let rs = self
                .ext
                .rich_styles
                .get(&(r, c))
                .copied()
                .unwrap_or_default();
            let bg = rs.bg_rgba.or(if cell.shaded && r >= self.header_rows {
                Some(0xF1F5_F9FF)
            } else {
                None
            });
            sheet.set_cell_style(
                coord,
                cell.align.to_bnc_horiz(),
                rs.vert_align,
                cell.bold,
                rs.italic,
                bg,
                rs.fg_rgba,
            );
            if let Some(rec) = sheet.cells.get_mut(&coord) {
                rec.shaded = cell.shaded;
            }
            if cell.row_span > 1 || cell.col_span > 1 {
                let _ =
                    sheet.add_merge_region(MergeRegion::new(r, c, cell.row_span, cell.col_span));
            }
        }

        for (&(r, c), tv) in &self.ext.typed_values {
            if !self.cells.contains_key(&(r, c)) {
                sheet.set_cell_value(CellCoord::new(r, c), tv.clone());
            }
        }

        for (&(r, c), f_str) in &self.ext.formulas {
            let coord = CellCoord::new(r, c);
            let prev_val = sheet.get_value(coord);
            let _ = sheet.set_cell_formula(coord, f_str.clone(), budget);
            if !matches!(prev_val, CalcValue::Empty) {
                if let Some(rec) = sheet.cells.get_mut(&coord) {
                    rec.value = prev_val;
                }
            }
        }

        for (&(r, c), fmt) in &self.ext.formats {
            sheet.set_cell_format(CellCoord::new(r, c), fmt.clone());
        }
        for (&(r, c), cr) in &self.ext.cond_rules {
            sheet.set_cell_conditional(CellCoord::new(r, c), cr.clone());
        }
        for (&(r, c), bd) in &self.ext.borders {
            sheet.set_cell_borders(CellCoord::new(r, c), *bd);
        }
        for &hr in &self.ext.hidden_rows {
            sheet.visibility.set_visible(hr, false);
        }

        Ok(sheet)
    }

    pub fn sync_from_sheet_model(&mut self, sheet: &TableSheetModel) {
        self.name = sheet.name.clone();
        self.rows = sheet.rows;
        self.cols = sheet.cols;
        self.header_rows = sheet.header_rows;
        self.repeat_header_rows = sheet.repeat_header_rows;
        self.col_widths_pt = sheet.col_widths_pt.clone();
        self.default_row_height_pt = sheet.row_heights_pt.first().copied().unwrap_or(22.0);

        self.ext.header_cols = sheet.header_cols;
        self.ext.footer_rows = sheet.footer_rows;
        self.ext.freeze_header_cols = sheet.freeze_header_cols;
        self.ext.row_heights_pt = sheet.row_heights_pt.clone();

        self.cells.clear();
        self.ext.typed_values.clear();
        self.ext.rich_styles.clear();

        for (&coord, rec) in &sheet.cells {
            if rec.is_trivially_empty() && !sheet.formulas.contains_key(&coord) {
                continue;
            }
            let (row_span, col_span) = match sheet.merges.role_of(coord) {
                MergeCellRole::Origin { row_span, col_span } => (row_span, col_span),
                _ => (rec.row_span.max(1), rec.col_span.max(1)),
            };
            if !matches!(rec.value, CalcValue::Empty) {
                self.ext
                    .typed_values
                    .insert((coord.row, coord.col), rec.value.clone());
            }
            if rec.italic
                || rec.bg_rgba.is_some()
                || rec.fg_rgba.is_some()
                || rec.vert_align != BncVertAlign::Middle
            {
                self.ext.rich_styles.insert(
                    (coord.row, coord.col),
                    TableRichCellStyle {
                        vert_align: rec.vert_align,
                        italic: rec.italic,
                        bg_rgba: rec.bg_rgba,
                        fg_rgba: rec.fg_rgba,
                    },
                );
            }
            self.cells.insert(
                (coord.row, coord.col),
                TableCell {
                    value: CellValue::from_calc_value(&rec.value),
                    align: CellAlign::from_bnc_horiz(rec.horiz_align),
                    row_span,
                    col_span,
                    bold: rec.bold,
                    shaded: rec.shaded,
                },
            );
        }

        self.ext.formulas = sheet
            .formulas
            .iter()
            .map(|(k, v)| ((k.row, k.col), v.clone()))
            .collect();
        self.ext.formats = sheet
            .formats
            .iter()
            .map(|(k, v)| ((k.row, k.col), v.clone()))
            .collect();
        self.ext.cond_rules = sheet
            .cond_rules
            .iter()
            .map(|(k, v)| ((k.row, k.col), v.clone()))
            .collect();
        self.ext.borders = sheet
            .borders
            .iter()
            .map(|(k, v)| ((k.row, k.col), *v))
            .collect();

        let mut hidden = Vec::new();
        for r in 0..sheet.rows {
            if !sheet.visibility.is_visible(r) {
                hidden.push(r);
            }
        }
        self.ext.hidden_rows = hidden;
    }
}

fn encode_datalist_message(entries: &[(u32, String)]) -> RawMessage {
    let mut raw_entries = Vec::with_capacity(entries.len());
    for (key, val) in entries {
        let mut ent = RawMessage::default();
        ent.set_varint(1, *key as u64);
        ent.set_varint(2, 1);
        ent.set_str(3, val);
        raw_entries.push(ent.encode());
    }
    let mut msg = RawMessage::default();
    msg.set_varint(1, 1);
    msg.set_varint(2, (entries.len() as u64) + 1);
    msg.replace_repeated_bytes(3, raw_entries);
    msg
}

fn decode_datalist_message(msg: &RawMessage) -> Result<BTreeMap<u32, String>, WireError> {
    let mut out = BTreeMap::new();
    for ent_b in msg.get_all_bytes(3) {
        let ent = RawMessage::decode(ent_b)?;
        let k = ent.get_varint(1).unwrap_or(0) as u32;
        let s = ent.get_str(3)?.unwrap_or("").to_string();
        out.insert(k, s);
    }
    Ok(out)
}

fn resolve_header_bucket_ids(field_bytes: &[u8]) -> Vec<ObjectId> {
    let mut ids = Vec::new();
    if let Ok(direct_id) = decode_reference(field_bytes) {
        ids.push(direct_id);
    }
    if let Ok(sub) = RawMessage::decode(field_bytes) {
        for rb in sub.get_all_bytes(2) {
            if let Ok(id) = decode_reference(rb) {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
    }
    ids
}

fn decode_header_buckets_6006(
    bucket_ids: &[ObjectId],
    all_objs: &BTreeMap<ObjectId, &ArchiveObject>,
) -> Result<(BTreeMap<u32, f32>, Vec<u32>), WireError> {
    let mut size_map = BTreeMap::new();
    let mut hidden = Vec::new();
    for bid in bucket_ids {
        let Some(obj) = all_objs.get(bid) else {
            continue;
        };
        if obj.primary_type() != Some(MSG_TABLE_HEADER_BUCKET) {
            continue;
        }
        let Some(msg) = obj.primary_message() else {
            continue;
        };
        for eb in msg.get_all_bytes(2) {
            let ent = RawMessage::decode(eb)?;
            let idx = ent.get_varint(1).unwrap_or(0) as u32;
            if let Some(sz) = ent.get_f32(2) {
                if sz.is_finite() && sz > 0.0 {
                    size_map.insert(idx, sz);
                }
            }
            if ent.get_varint(3).unwrap_or(0) != 0 && !hidden.contains(&idx) {
                hidden.push(idx);
            }
        }
    }
    hidden.sort_unstable();
    Ok((size_map, hidden))
}

fn intern_cell_style_props(
    defs: &mut Vec<(u32, CellStyleProperties)>,
    props: CellStyleProperties,
) -> Option<u32> {
    if let Some((k, _)) = defs.iter().find(|(_, existing)| *existing == props) {
        return Some(*k);
    }
    if defs.len() + 1 >= MAX_CELL_STYLE_TABLE_ENTRIES {
        return None;
    }
    let key = (defs.len() as u32) + 2;
    defs.push((key, props));
    Some(key)
}

pub fn encode_table_archive_objects(table: &PagesTable) -> Vec<ArchiveObject> {
    let budget = SecurityBudget::batch_corpus();
    let mut cell_style_defs: Vec<(u32, CellStyleProperties)> = Vec::new();
    let mut cell_style_keys: BTreeMap<(u32, u32), u32> = BTreeMap::new();
    for (&(r, c), rs) in &table.ext.rich_styles {
        let borders = table.ext.borders.get(&(r, c)).copied().unwrap_or_default();
        let props = CellStyleProperties {
            fill_rgba: rs.bg_rgba,
            vert_align: (rs.vert_align != BncVertAlign::Middle).then_some(rs.vert_align),
            borders,
        };
        if !props.is_empty() {
            let key = intern_cell_style_props(&mut cell_style_defs, props);
            if let Some(k) = key {
                cell_style_keys.insert((r, c), k);
            }
        }
    }
    for (&(r, c), &borders) in &table.ext.borders {
        if cell_style_keys.contains_key(&(r, c)) {
            continue;
        }
        let props = CellStyleProperties {
            fill_rgba: None,
            vert_align: None,
            borders,
        };
        if !props.is_empty() {
            if let Some(k) = intern_cell_style_props(&mut cell_style_defs, props) {
                cell_style_keys.insert((r, c), k);
            }
        }
    }

    let packed = match table.to_sheet_model(&budget) {
        Ok(mut sh) => {
            for (&(r, c), &sk) in &cell_style_keys {
                let has_border = table.ext.borders.contains_key(&(r, c));
                let has_non_white_bg = table
                    .ext
                    .rich_styles
                    .get(&(r, c))
                    .and_then(|rs| rs.bg_rgba)
                    .is_some_and(|bg| bg != 0xFFFF_FFFF && (bg & 0xFF) > 0);
                if table.cells.contains_key(&(r, c)) || has_border || has_non_white_bg {
                    let entry = sh.cells.entry(CellCoord::new(r, c)).or_default();
                    entry.style_key = Some(sk);
                }
            }
            sh.pack_bnc_v5_tiles()
        }
        Err(_) => PackedTableBncArchive {
            name: table.name.clone(),
            rows: table.rows,
            cols: table.cols,
            header_rows: table.header_rows,
            header_cols: table.ext.header_cols,
            footer_rows: table.ext.footer_rows,
            repeat_header_rows: table.repeat_header_rows,
            freeze_header_cols: table.ext.freeze_header_cols,
            col_widths_pt: table.col_widths_pt.clone(),
            row_heights_pt: table.ext.row_heights_pt.clone(),
            tiles: Vec::new(),
            string_entries: TableDataInterner::default().entries().to_vec(),
            formula_entries: Vec::new(),
            format_entries: Vec::new(),
            cond_rule_entries: Vec::new(),
            border_entries: Vec::new(),
            visibility_words: Vec::new(),
        },
    };

    let base_aux_id = table
        .table_model_id
        .0
        .saturating_mul(16)
        .saturating_add(700_000);
    let col_bucket_id = ObjectId(base_aux_id + 1);
    let row_bucket_id = ObjectId(base_aux_id + 2);
    let cell_style_id = ObjectId(base_aux_id + 3);
    let style_table_id = ObjectId(base_aux_id + 4);
    let formula_table_id = ObjectId(base_aux_id + 5);
    let format_table_id = ObjectId(base_aux_id + 6);
    let cond_table_id = ObjectId(base_aux_id + 7);
    let stroke_layer_id = ObjectId(base_aux_id + 8);
    let stroke_preset_id = ObjectId(base_aux_id + 9);

    let data_list_msg = encode_datalist_message(&packed.string_entries);
    let data_list_obj = ArchiveObject::new_single(
        table.string_table_id,
        MSG_TABLE_DATA_LIST,
        vec![1, 0, 5],
        data_list_msg,
    );

    let col_bucket_obj =
        encode_header_bucket_6006(&col_bucket_id, &packed.col_widths_pt, &[], table.rows);
    let row_bucket_obj = encode_header_bucket_6006(
        &row_bucket_id,
        &packed.row_heights_pt,
        &table.ext.hidden_rows,
        table.cols,
    );

    let mut cell_style_msg = RawMessage::default();
    let mut style_ident = RawMessage::default();
    style_ident.set_str(2, "tableCell-0-bodyStyle");
    cell_style_msg.set_bytes(1, style_ident.encode());
    cell_style_msg.set_varint(10, 4);
    let cell_style_obj = ArchiveObject::new_single(
        cell_style_id,
        MSG_TABLE_CELL_STYLE,
        vec![1, 0, 5],
        cell_style_msg,
    );

    let mut style_dl_entries: Vec<Vec<u8>> = Vec::with_capacity(1 + cell_style_defs.len());
    let mut style_dl_refs: Vec<ObjectId> = Vec::with_capacity(1 + cell_style_defs.len());
    let mut style_ent = RawMessage::default();
    style_ent.set_varint(1, 1);
    style_ent.set_varint(2, 1);
    style_ent.set_bytes(4, encode_reference(cell_style_id));
    style_dl_entries.push(style_ent.encode());
    style_dl_refs.push(cell_style_id);

    let mut extra_style_objs: Vec<ArchiveObject> = Vec::with_capacity(cell_style_defs.len());
    let style_id_base = table
        .table_model_id
        .0
        .saturating_mul(MAX_CELL_STYLE_TABLE_ENTRIES as u64)
        .saturating_add(90_000_000);
    for (idx, (key, props)) in cell_style_defs.iter().enumerate() {
        let sid = ObjectId(style_id_base.saturating_add(idx as u64 + 1));
        let mut smsg = RawMessage::default();
        let mut sident = RawMessage::default();
        sident.set_str(2, &format!("tableCell-{}-style", key));
        smsg.set_bytes(1, sident.encode());
        smsg.set_varint(10, 4);
        smsg.set_bytes(11, encode_cell_style_properties_archive(props).encode());
        extra_style_objs.push(ArchiveObject::new_single(
            sid,
            MSG_TABLE_CELL_STYLE,
            vec![1, 0, 5],
            smsg,
        ));
        let mut ent = RawMessage::default();
        ent.set_varint(1, *key as u64);
        ent.set_varint(2, 1);
        ent.set_bytes(4, encode_reference(sid));
        style_dl_entries.push(ent.encode());
        style_dl_refs.push(sid);
    }

    let mut style_dl_msg = RawMessage::default();
    style_dl_msg.set_varint(1, 2);
    style_dl_msg.set_varint(2, (style_dl_entries.len() as u64) + 1);
    style_dl_msg.replace_repeated_bytes(3, style_dl_entries);
    let mut style_dl_obj = ArchiveObject::new_single(
        style_table_id,
        MSG_TABLE_DATA_LIST,
        vec![1, 0, 5],
        style_dl_msg,
    );
    style_dl_obj.set_object_references(style_dl_refs.clone());

    let mut aux_objs = vec![col_bucket_obj, row_bucket_obj, cell_style_obj, style_dl_obj];
    aux_objs.extend(extra_style_objs);
    let mut model_refs = vec![
        table.string_table_id,
        col_bucket_id,
        row_bucket_id,
        cell_style_id,
        style_table_id,
    ];
    for sid in style_dl_refs.into_iter().skip(1) {
        model_refs.push(sid);
    }

    let mut tile_objs = Vec::with_capacity(packed.tiles.len().max(1));
    let mut tile_entries_encoded = Vec::with_capacity(packed.tiles.len().max(1));

    for (ti, bnc_tile) in packed.tiles.iter().enumerate() {
        let tid = if ti == 0 {
            table.tile_id
        } else if let Some(&eid) = table.ext.extra_tile_ids.get(ti - 1) {
            eid
        } else {
            ObjectId(table.tile_id.0 + 10_000 + (ti as u64))
        };
        model_refs.push(tid);

        let mut encoded_rows = Vec::new();
        for local_r in bnc_tile.row_occupancy.iter_occupied_rows() {
            if let Some(enc_r) = &bnc_tile.rows[local_r as usize] {
                encoded_rows.push(enc_r.to_wire_row_bytes());
            }
        }
        let tile_row_span = ((bnc_tile.tile_bucket + 1) * (BNC_TILE_MAX_ROWS as u32))
            .min(table.rows)
            .saturating_sub(bnc_tile.tile_bucket * (BNC_TILE_MAX_ROWS as u32));

        let mut tile_msg = RawMessage::default();
        tile_msg.set_varint(1, table.cols.saturating_sub(1) as u64);
        tile_msg.set_varint(2, tile_row_span.saturating_sub(1) as u64);
        tile_msg.set_varint(3, table.cells.len() as u64);
        tile_msg.set_varint(4, tile_row_span as u64);
        tile_msg.replace_repeated_bytes(5, encoded_rows);
        tile_msg.set_varint(6, 5);
        tile_msg.set_varint(7, 1);
        tile_objs.push(ArchiveObject::new_single(
            tid,
            MSG_TABLE_TILE,
            vec![1, 0, 5],
            tile_msg,
        ));

        let mut tile_entry = RawMessage::default();
        tile_entry.set_varint(1, bnc_tile.tile_bucket as u64);
        tile_entry.set_bytes(2, encode_reference(tid));
        tile_entries_encoded.push(tile_entry.encode());
    }

    if tile_objs.is_empty() {
        let mut tile_msg = RawMessage::default();
        tile_msg.set_varint(6, 5);
        tile_msg.set_varint(7, 1);
        tile_objs.push(ArchiveObject::new_single(
            table.tile_id,
            MSG_TABLE_TILE,
            vec![1, 0, 5],
            tile_msg,
        ));
        model_refs.push(table.tile_id);
        let mut tile_entry = RawMessage::default();
        tile_entry.set_varint(1, 0);
        tile_entry.set_bytes(2, encode_reference(table.tile_id));
        tile_entries_encoded.push(tile_entry.encode());
    }

    let mut row_hdr_storage = RawMessage::default();
    row_hdr_storage.set_varint(1, (table.header_rows.max(1)) as u64);
    row_hdr_storage.set_bytes(2, encode_reference(row_bucket_id));

    let mut tile_storage = RawMessage::default();
    tile_storage.replace_repeated_bytes(1, tile_entries_encoded);
    tile_storage.set_varint(2, BNC_TILE_MAX_ROWS as u64);

    let mut data_store = RawMessage::default();
    data_store.set_bytes(1, row_hdr_storage.encode());
    data_store.set_bytes(2, encode_reference(col_bucket_id));
    data_store.set_bytes(3, tile_storage.encode());
    data_store.set_bytes(4, encode_reference(table.string_table_id));
    data_store.set_bytes(5, encode_reference(style_table_id));
    data_store.set_varint(14, 4);

    if !packed.formula_entries.is_empty() {
        let f_obj = ArchiveObject::new_single(
            formula_table_id,
            MSG_TABLE_DATA_LIST,
            vec![1, 0, 5],
            encode_datalist_message(&packed.formula_entries),
        );
        data_store.set_bytes(6, encode_reference(formula_table_id));
        model_refs.push(formula_table_id);
        aux_objs.push(f_obj);
    }
    if !packed.format_entries.is_empty() {
        let fmt_obj = ArchiveObject::new_single(
            format_table_id,
            MSG_TABLE_DATA_LIST,
            vec![1, 0, 5],
            encode_datalist_message(&packed.format_entries),
        );
        data_store.set_bytes(11, encode_reference(format_table_id));
        model_refs.push(format_table_id);
        aux_objs.push(fmt_obj);
    }
    if !packed.cond_rule_entries.is_empty() {
        let c_obj = ArchiveObject::new_single(
            cond_table_id,
            MSG_TABLE_DATA_LIST,
            vec![1, 0, 5],
            encode_datalist_message(&packed.cond_rule_entries),
        );
        data_store.set_bytes(12, encode_reference(cond_table_id));
        model_refs.push(cond_table_id);
        aux_objs.push(c_obj);
    }
    if !packed.border_entries.is_empty() {
        let mut stroke_msg = encode_datalist_message(&packed.border_entries);
        stroke_msg.set_varint(1, 2);
        stroke_msg.set_varint(2, table.cols as u64);
        stroke_msg.set_varint(4, table.rows as u64);
        let s_layer = ArchiveObject::new_single(
            stroke_layer_id,
            MSG_TABLE_STROKE_LAYER,
            vec![1, 0, 5],
            stroke_msg,
        );
        let mut preset_msg = RawMessage::default();
        preset_msg.set_bytes(1, encode_reference(stroke_layer_id));
        let mut s_preset = ArchiveObject::new_single(
            stroke_preset_id,
            MSG_TABLE_STROKE_PRESET,
            vec![1, 0, 5],
            preset_msg,
        );
        s_preset.set_object_references(vec![stroke_layer_id]);
        data_store.set_bytes(16, encode_reference(stroke_layer_id));
        model_refs.push(stroke_layer_id);
        model_refs.push(stroke_preset_id);
        aux_objs.push(s_layer);
        aux_objs.push(s_preset);
    }

    let avg_col_w = if table.col_widths_pt.is_empty() {
        140.0f64
    } else {
        (table.col_widths_pt.iter().sum::<f32>() / (table.col_widths_pt.len() as f32)) as f64
    };

    let mut model_msg = RawMessage::default();
    model_msg.set_str(1, &format!("pgx2-table-{}", table.table_model_id.0));
    model_msg.set_bytes(4, data_store.encode());
    model_msg.set_varint(6, table.rows as u64);
    model_msg.set_varint(7, table.cols as u64);
    model_msg.set_str(8, &table.name);
    model_msg.set_varint(9, table.header_rows as u64);
    if table.ext.header_cols > 0 {
        model_msg.set_varint(10, table.ext.header_cols as u64);
    }
    if table.ext.footer_rows > 0 {
        model_msg.set_varint(11, table.ext.footer_rows as u64);
    }
    model_msg.set_bool(12, table.repeat_header_rows);
    if table.ext.freeze_header_cols {
        model_msg.set_bool(14, true);
    }
    model_msg.set_f64(16, table.default_row_height_pt as f64);
    model_msg.set_f64(17, avg_col_w);
    model_msg.set_bytes(18, encode_reference(cell_style_id));
    if table.ext.legacy_style {
        model_msg.set_bool(95, true);
    }

    let mut model_obj = ArchiveObject::new_single(
        table.table_model_id,
        MSG_TABLE_MODEL,
        vec![1, 0, 5],
        model_msg,
    );
    model_obj.set_object_references(model_refs);

    let mut drawable_super = RawMessage::default();
    if let Some((_, x_pt, y_pt)) = table.ext.floating_pos_pt {
        let total_w: f32 = table.col_widths_pt.iter().sum::<f32>().max(60.0);
        let total_h: f32 = if !table.ext.row_heights_pt.is_empty() {
            table.ext.row_heights_pt.iter().sum::<f32>().max(20.0)
        } else {
            (table.rows as f32 * table.default_row_height_pt.max(18.0)).max(20.0)
        };
        let mut pt_msg = RawMessage::default();
        pt_msg.set_f32(1, x_pt);
        pt_msg.set_f32(2, y_pt);
        let mut sz_msg = RawMessage::default();
        sz_msg.set_f32(1, total_w);
        sz_msg.set_f32(2, total_h);
        let mut geom_msg = RawMessage::default();
        geom_msg.set_bytes(1, pt_msg.encode());
        geom_msg.set_bytes(2, sz_msg.encode());
        drawable_super.set_bytes(1, geom_msg.encode());
    } else {
        drawable_super.set_varint(1, 1);
    }
    let mut info_msg = RawMessage::default();
    info_msg.set_bytes(1, drawable_super.encode());
    info_msg.set_bytes(2, encode_reference(table.table_model_id));
    let mut info_obj =
        ArchiveObject::new_single(table.table_info_id, MSG_TABLE_INFO, vec![1, 0, 5], info_msg);
    info_obj.set_object_references(vec![table.table_model_id]);

    let mut out = Vec::new();
    if table.ext.floating_pos_pt.is_none() {
        let mut attach_msg = RawMessage::default();
        attach_msg.set_bytes(1, encode_reference(table.table_info_id));
        let mut attach_obj = ArchiveObject::new_single(
            table.attachment_id,
            MSG_DRAWABLE_ATTACHMENT,
            vec![1, 0, 5],
            attach_msg,
        );
        attach_obj.set_object_references(vec![table.table_info_id]);
        out.push(attach_obj);
    }
    out.push(info_obj);
    out.push(model_obj);
    out.extend(tile_objs);
    out.push(data_list_obj);
    out.extend(aux_objs);
    out
}

fn encode_header_bucket_6006_ref(
    bucket_id: &ObjectId,
    sizes_pt: &[f32],
    hidden_indices: &[u32],
    cross_count: u32,
) -> ArchiveObject {
    encode_header_bucket_6006(bucket_id, sizes_pt, hidden_indices, cross_count)
}

fn encode_header_bucket_6006(
    bucket_id: &ObjectId,
    sizes_pt: &[f32],
    hidden_indices: &[u32],
    cross_count: u32,
) -> ArchiveObject {
    let mut entries = Vec::with_capacity(sizes_pt.len());
    for (idx, &sz) in sizes_pt.iter().enumerate() {
        let idx_u32 = idx as u32;
        let hiding = if hidden_indices.contains(&idx_u32) {
            1u64
        } else {
            0u64
        };
        let mut ent = RawMessage::default();
        ent.set_varint(1, idx_u32 as u64);
        ent.set_f32(2, sz);
        ent.set_varint(3, hiding);
        ent.set_varint(4, cross_count as u64);
        entries.push(ent.encode());
    }
    let mut msg = RawMessage::default();
    msg.set_varint(1, 1);
    if !entries.is_empty() {
        msg.replace_repeated_bytes(2, entries);
    }
    ArchiveObject::new_single(*bucket_id, MSG_TABLE_HEADER_BUCKET, vec![1, 0, 5], msg)
}

fn decode_legacy_compact_2b_cell(
    buf: &[u8],
    mut pos: usize,
    strings: &BTreeMap<u32, String>,
) -> Result<TableCell, WireError> {
    let flags = buf[pos];
    pos += 2;

    let kind = flags & 0x07;
    let align = CellAlign::from_bits(flags >> 3);
    let has_span = ((flags >> 5) & 1) != 0;
    let bold = ((flags >> 6) & 1) != 0;
    let shaded = ((flags >> 7) & 1) != 0;

    let (row_span, col_span) = if has_span {
        if pos + 4 > buf.len() {
            return Err(WireError::UnexpectedEof);
        }
        let rs = u16::from_le_bytes([buf[pos], buf[pos + 1]]);
        let cs = u16::from_le_bytes([buf[pos + 2], buf[pos + 3]]);
        pos += 4;
        (rs.max(1), cs.max(1))
    } else {
        (1, 1)
    };

    let value = match kind {
        0 => CellValue::Empty,
        1 => {
            if pos + 4 > buf.len() {
                return Err(WireError::UnexpectedEof);
            }
            let key = u32::from_le_bytes([buf[pos], buf[pos + 1], buf[pos + 2], buf[pos + 3]]);
            CellValue::Text(strings.get(&key).cloned().unwrap_or_default())
        }
        2 => {
            if pos + 8 > buf.len() {
                return Err(WireError::UnexpectedEof);
            }
            let mut arr = [0u8; 8];
            arr.copy_from_slice(&buf[pos..pos + 8]);
            CellValue::Number(f64::from_le_bytes(arr))
        }
        3 => {
            if pos + 1 > buf.len() {
                return Err(WireError::UnexpectedEof);
            }
            CellValue::Bool(buf[pos] != 0)
        }
        _ => CellValue::Empty,
    };

    Ok(TableCell {
        value,
        align,
        row_span,
        col_span,
        bold,
        shaded,
    })
}

#[allow(clippy::too_many_arguments)]
fn apply_decoded_bnc_record(
    row_idx: u32,
    col_u32: u32,
    rec: &pgx2_table::BncV5CellRecord,
    formula_map: &BTreeMap<u32, String>,
    format_map: &BTreeMap<u32, String>,
    cond_map: &BTreeMap<u32, String>,
    border_map: &BTreeMap<u32, String>,
    cell_style_map: &BTreeMap<u32, CellStyleProperties>,
    out_cells: &mut BTreeMap<(u32, u32), TableCell>,
    out_ext: &mut TableRichMetadata,
) {
    if !matches!(rec.value, CalcValue::Empty) {
        out_ext
            .typed_values
            .insert((row_idx, col_u32), rec.value.clone());
    }
    if let Some(fk) = rec.formula_key {
        if let Some(f_str) = formula_map.get(&fk) {
            out_ext.formulas.insert((row_idx, col_u32), f_str.clone());
        }
    }
    if let Some(fmk) = rec.format_key {
        if let Some(spec) = format_map.get(&fmk) {
            out_ext
                .formats
                .insert((row_idx, col_u32), CellDataFormat::decode_spec_string(spec));
        }
    }
    if let Some(ck) = rec.cond_rule_key {
        if let Some(spec) = cond_map.get(&ck) {
            out_ext.cond_rules.insert(
                (row_idx, col_u32),
                ConditionalFormatRuleSet::decode_spec_string(spec),
            );
        }
    }
    let style_props = rec.style_key.and_then(|sk| cell_style_map.get(&sk));
    let mut bbox = rec
        .border_key
        .and_then(|bk| border_map.get(&bk))
        .map(|spec| CellBorderBox::decode_spec_string(spec));
    if let Some(sp) = style_props {
        if sp.borders.top.is_some()
            || sp.borders.right.is_some()
            || sp.borders.bottom.is_some()
            || sp.borders.left.is_some()
        {
            match &mut bbox {
                Some(b) => merge_border_box_missing(b, &sp.borders),
                None => bbox = Some(sp.borders),
            }
        }
    }
    if let Some(b) = bbox {
        out_ext.borders.insert((row_idx, col_u32), b);
    }
    let bg_rgba = rec
        .bg_rgba
        .or_else(|| style_props.and_then(|s| s.fill_rgba));
    let vert_align = if rec.vert_align != BncVertAlign::Middle {
        rec.vert_align
    } else {
        style_props
            .and_then(|s| s.vert_align)
            .unwrap_or(rec.vert_align)
    };
    if rec.italic
        || bg_rgba.is_some()
        || rec.fg_rgba.is_some()
        || vert_align != BncVertAlign::Middle
    {
        out_ext.rich_styles.insert(
            (row_idx, col_u32),
            TableRichCellStyle {
                vert_align,
                italic: rec.italic,
                bg_rgba,
                fg_rgba: rec.fg_rgba,
            },
        );
    }

    out_cells.insert(
        (row_idx, col_u32),
        TableCell {
            value: CellValue::from_calc_value(&rec.value),
            align: CellAlign::from_bnc_horiz(rec.horiz_align),
            row_span: rec.row_span.max(1),
            col_span: rec.col_span.max(1),
            bold: rec.bold,
            shaded: rec.shaded,
        },
    );
}

#[allow(clippy::too_many_arguments)]
fn decode_tile_row_into_table(
    row_bytes: &[u8],
    row_base_offset: u32,
    header_rows: u32,
    strings: &BTreeMap<u32, String>,
    rich_texts: &BTreeMap<u32, String>,
    formula_map: &BTreeMap<u32, String>,
    format_map: &BTreeMap<u32, String>,
    cond_map: &BTreeMap<u32, String>,
    border_map: &BTreeMap<u32, String>,
    cell_style_map: &BTreeMap<u32, CellStyleProperties>,
    out_cells: &mut BTreeMap<(u32, u32), TableCell>,
    out_ext: &mut TableRichMetadata,
) -> Result<(), WireError> {
    let row_msg = RawMessage::decode(row_bytes)?;
    let row_idx = row_base_offset + (row_msg.get_varint(1).unwrap_or(0) as u32);
    let (buf, offsets, prefer_v1) = match (row_msg.get_bytes(6), row_msg.get_bytes(7)) {
        (Some(b6), Some(o7)) if !b6.is_empty() => (b6, o7, false),
        _ => match (row_msg.get_bytes(3), row_msg.get_bytes(4)) {
            (Some(b3), Some(o4)) if !b3.is_empty() => (b3, o4, true),
            _ => return Ok(()),
        },
    };

    let slot_count = offsets.len() / 2;
    let mut active_offsets: Vec<(usize, usize)> = Vec::new();
    for col in 0..slot_count {
        let off = u16::from_le_bytes([offsets[col * 2], offsets[col * 2 + 1]]);
        if off != TST_EMPTY_CELL_SENTINEL {
            active_offsets.push((col, off as usize));
        }
    }
    let mut sorted_bounds: Vec<usize> = active_offsets.iter().map(|&(_, o)| o).collect();
    sorted_bounds.push(buf.len());
    sorted_bounds.sort_unstable();
    sorted_bounds.dedup();

    for &(col, pos) in &active_offsets {
        if pos + 2 > buf.len() {
            return Err(WireError::UnexpectedEof);
        }
        let col_u32 = col as u32;
        if !prefer_v1 && buf[pos] == 5 && pos + 12 <= buf.len() {
            if let Some(cur) = BncV5Cursor::open(buf, pos) {
                let rec = cur.decode_record(row_idx < header_rows, strings, rich_texts);
                apply_decoded_bnc_record(
                    row_idx,
                    col_u32,
                    &rec,
                    formula_map,
                    format_map,
                    cond_map,
                    border_map,
                    cell_style_map,
                    out_cells,
                    out_ext,
                );
                continue;
            }
        }

        let cell_end = sorted_bounds
            .iter()
            .copied()
            .find(|&b| b > pos)
            .unwrap_or(buf.len());
        if (1..=4).contains(&buf[pos]) && pos + 12 <= cell_end {
            if let Some(rec) = decode_bnc_v1_cell_record(
                buf,
                pos,
                cell_end,
                row_idx < header_rows,
                strings,
                rich_texts,
            ) {
                apply_decoded_bnc_record(
                    row_idx,
                    col_u32,
                    &rec,
                    formula_map,
                    format_map,
                    cond_map,
                    border_map,
                    cell_style_map,
                    out_cells,
                    out_ext,
                );
                continue;
            }
        }

        let cell = decode_legacy_compact_2b_cell(buf, pos, strings)?;
        if !matches!(cell.value, CellValue::Empty) {
            out_ext
                .typed_values
                .insert((row_idx, col_u32), cell.value.to_calc_value());
        }
        out_cells.insert((row_idx, col_u32), cell);
    }
    Ok(())
}

fn decode_rich_text_datalist(
    rt_table_id: ObjectId,
    all_objs: &BTreeMap<ObjectId, &ArchiveObject>,
) -> Result<BTreeMap<u32, String>, WireError> {
    let mut out = BTreeMap::new();
    let rt_obj = match all_objs.get(&rt_table_id) {
        Some(o) => *o,
        None => return Ok(out),
    };
    let rt_msg = match rt_obj.primary_message() {
        Some(m) => m,
        None => return Ok(out),
    };
    for ent_b in rt_msg.get_all_bytes(3) {
        let ent = RawMessage::decode(ent_b)?;
        let key = ent.get_varint(1).unwrap_or(0) as u32;
        if let Some(payload_ref_b) = ent.get_bytes(9) {
            let payload_id = decode_reference(payload_ref_b)?;
            if let Some(p_obj) = all_objs.get(&payload_id) {
                let storage_id = if p_obj.primary_type() == Some(MSG_TABLE_RICH_PAYLOAD) {
                    p_obj
                        .primary_message()
                        .and_then(|m| m.get_bytes(1))
                        .and_then(|b| decode_reference(b).ok())
                } else if p_obj.primary_type() == Some(MSG_STORAGE) {
                    Some(payload_id)
                } else {
                    None
                };
                if let Some(sid) = storage_id {
                    if let Some(st_obj) = all_objs.get(&sid) {
                        if let Some(st_msg) = st_obj.primary_message() {
                            let mut text = String::new();
                            for ch in st_msg.get_all_bytes(3) {
                                if let Ok(s) = std::str::from_utf8(ch) {
                                    text.push_str(s);
                                }
                            }
                            out.insert(key, text);
                        }
                    }
                }
            }
        }
    }
    Ok(out)
}

fn decode_referenced_or_inline_datalist(
    ds_msg: &RawMessage,
    ref_field: u32,
    legacy_inline_field: u32,
    all_objs: &BTreeMap<ObjectId, &ArchiveObject>,
) -> Result<BTreeMap<u32, String>, WireError> {
    if let Some(ref_b) = ds_msg.get_bytes(ref_field) {
        if let Ok(obj_id) = decode_reference(ref_b) {
            if let Some(obj) = all_objs.get(&obj_id) {
                if matches!(
                    obj.primary_type(),
                    Some(MSG_TABLE_DATA_LIST | MSG_TABLE_STROKE_LAYER | MSG_TABLE_STROKE_PRESET)
                ) {
                    if let Some(m) = obj.primary_message() {
                        let decoded = decode_datalist_message(m)?;
                        if !decoded.is_empty() {
                            return Ok(decoded);
                        }
                    }
                }
            }
        }
    }
    if let Some(inline_b) = ds_msg.get_bytes(legacy_inline_field) {
        return decode_datalist_message(&RawMessage::decode(inline_b)?);
    }
    Ok(BTreeMap::new())
}

pub fn decode_table_from_objects(
    attachment_id: ObjectId,
    anchor_utf16: u32,
    all_objs: &BTreeMap<ObjectId, &ArchiveObject>,
) -> Result<Option<PagesTable>, ModelError> {
    let attach = match all_objs.get(&attachment_id) {
        Some(o) if o.primary_type() == Some(MSG_DRAWABLE_ATTACHMENT) => *o,
        _ => return Ok(None),
    };
    let drawable_id = match attach.primary_message().and_then(|m| m.get_bytes(1)) {
        Some(b) => decode_reference(b)?,
        None => return Ok(None),
    };
    decode_table_from_info_object(attachment_id, drawable_id, anchor_utf16, None, all_objs)
}

pub fn decode_table_from_info_object(
    attachment_id: ObjectId,
    drawable_id: ObjectId,
    anchor_utf16: u32,
    floating_page_index: Option<u32>,
    all_objs: &BTreeMap<ObjectId, &ArchiveObject>,
) -> Result<Option<PagesTable>, ModelError> {
    let info_obj = match all_objs.get(&drawable_id) {
        Some(o) if o.primary_type() == Some(MSG_TABLE_INFO) => *o,
        _ => return Ok(None),
    };
    let floating_pos_pt = floating_page_index.map(|pidx| {
        let mut x_pt = 72.0f32;
        let mut y_pt = 72.0f32;
        if let Some(dr_b) = info_obj.primary_message().and_then(|m| m.get_bytes(1)) {
            if let Ok(dr) = RawMessage::decode(dr_b) {
                if let Some(gm_b) = dr.get_bytes(1) {
                    if let Ok(gm) = RawMessage::decode(gm_b) {
                        if let Some(pt_b) = gm.get_bytes(1) {
                            if let Ok(pt) = RawMessage::decode(pt_b) {
                                if let (Some(px), Some(py)) = (pt.get_f32(1), pt.get_f32(2)) {
                                    x_pt = px;
                                    y_pt = py;
                                }
                            }
                        }
                    }
                }
            }
        }
        (pidx, x_pt, y_pt)
    });
    let model_id = decode_reference(
        info_obj
            .primary_message()
            .and_then(|m| m.get_bytes(2))
            .ok_or(ModelError::CorruptTableGraph)?,
    )?;
    let model_obj = all_objs
        .get(&model_id)
        .copied()
        .ok_or(ModelError::CorruptTableGraph)?;
    let model_msg = model_obj
        .primary_message()
        .ok_or(ModelError::CorruptTableGraph)?;

    let rows = model_msg.get_varint(6).unwrap_or(0) as u32;
    let cols = model_msg.get_varint(7).unwrap_or(0) as u32;
    let name = model_msg.get_str(8)?.unwrap_or("").to_string();
    let explicit_hdr = model_msg.get_varint(9).map(|v| v as u32);
    let header_cols = model_msg.get_varint(10).unwrap_or(0) as u32;
    let footer_rows = model_msg.get_varint(11).unwrap_or(0) as u32;
    let repeat_header_rows = model_msg.get_bool(12).unwrap_or(true);
    let default_row_height_pt = model_msg.get_f64(16).unwrap_or(22.0).max(18.0) as f32;
    let default_col_w = model_msg.get_f64(17).unwrap_or(140.0) as f32;
    let freeze_header_cols = model_msg
        .get_bool(14)
        .or_else(|| model_msg.get_bool(92))
        .unwrap_or(false);

    let ds_msg = RawMessage::decode(
        model_msg
            .get_bytes(4)
            .ok_or(ModelError::CorruptTableGraph)?,
    )?;
    let header_rows = match explicit_hdr {
        Some(v) => v,
        None => {
            let hdr_bucket = ds_msg
                .get_bytes(1)
                .and_then(|b| RawMessage::decode(b).ok())
                .and_then(|m| m.get_varint(1))
                .unwrap_or(0) as u32;
            if hdr_bucket > 0 {
                hdr_bucket.min(rows)
            } else {
                0
            }
        }
    };

    let col_bucket_ids = ds_msg
        .get_bytes(2)
        .map(resolve_header_bucket_ids)
        .unwrap_or_default();
    let (real_col_widths, _) = decode_header_buckets_6006(&col_bucket_ids, all_objs)?;

    let row_bucket_ids = ds_msg
        .get_bytes(1)
        .map(resolve_header_bucket_ids)
        .unwrap_or_default();
    let (real_row_heights, mut hidden_rows) =
        decode_header_buckets_6006(&row_bucket_ids, all_objs)?;

    let mut col_widths_pt = Vec::with_capacity(cols as usize);
    let has_explicit_widths = !real_col_widths.is_empty() || model_msg.get_bytes(90).is_some();
    if !real_col_widths.is_empty() {
        for c in 0..cols {
            col_widths_pt.push(real_col_widths.get(&c).copied().unwrap_or(default_col_w));
        }
    } else if let Some(cw_bytes) = model_msg.get_bytes(90) {
        for ch in cw_bytes.as_chunks::<4>().0 {
            col_widths_pt.push(f32::from_le_bytes([ch[0], ch[1], ch[2], ch[3]]));
        }
    }
    while col_widths_pt.len() < cols as usize {
        col_widths_pt.push(default_col_w);
    }
    let total_w: f32 = col_widths_pt.iter().sum();
    if !has_explicit_widths && total_w > 486.0 && total_w > 0.0 {
        let scale = 482.0 / total_w;
        for w in &mut col_widths_pt {
            *w *= scale;
        }
    }

    let mut row_heights_pt = Vec::new();
    if !real_row_heights.is_empty() {
        for r in 0..rows {
            row_heights_pt.push(
                real_row_heights
                    .get(&r)
                    .copied()
                    .unwrap_or(default_row_height_pt),
            );
        }
    } else if let Some(rh_bytes) = model_msg.get_bytes(93) {
        for ch in rh_bytes.as_chunks::<4>().0 {
            row_heights_pt.push(f32::from_le_bytes([ch[0], ch[1], ch[2], ch[3]]));
        }
    }
    if hidden_rows.is_empty() {
        if let Some(hid_bytes) = model_msg.get_bytes(94) {
            for ch in hid_bytes.as_chunks::<4>().0 {
                hidden_rows.push(u32::from_le_bytes([ch[0], ch[1], ch[2], ch[3]]));
            }
        }
    }

    let _ = encode_header_bucket_6006_ref;
    let string_table_id =
        decode_reference(ds_msg.get_bytes(4).ok_or(ModelError::CorruptTableGraph)?)?;
    let rich_text_table_id = ds_msg.get_bytes(17).and_then(|b| decode_reference(b).ok());

    let formula_map = decode_referenced_or_inline_datalist(&ds_msg, 6, 91, all_objs)?;
    let format_map = decode_referenced_or_inline_datalist(&ds_msg, 11, 92, all_objs)?;
    let cond_map = decode_referenced_or_inline_datalist(&ds_msg, 12, 93, all_objs)?;
    let border_map = decode_referenced_or_inline_datalist(&ds_msg, 16, 94, all_objs)?;
    let cell_style_map = decode_style_table_cell_props(&ds_msg, all_objs);

    let tile_storage_msg =
        RawMessage::decode(ds_msg.get_bytes(3).ok_or(ModelError::CorruptTableGraph)?)?;
    let tile_entries_raw = tile_storage_msg.get_all_bytes(1);
    if tile_entries_raw.is_empty() {
        return Err(ModelError::CorruptTableGraph);
    }
    let tile_size = tile_storage_msg.get_varint(2).unwrap_or(256) as u32;
    let mut tile_refs: Vec<(u32, ObjectId)> = Vec::with_capacity(tile_entries_raw.len());
    for te_b in tile_entries_raw {
        let te = RawMessage::decode(te_b)?;
        let bucket = te.get_varint(1).unwrap_or(0) as u32;
        let tid = decode_reference(te.get_bytes(2).ok_or(ModelError::CorruptTableGraph)?)?;
        tile_refs.push((bucket * tile_size, tid));
    }
    let primary_tile_id = tile_refs[0].1;
    let extra_tile_ids: Vec<ObjectId> = tile_refs.iter().skip(1).map(|x| x.1).collect();

    let strings = match all_objs
        .get(&string_table_id)
        .and_then(|o| o.primary_message())
    {
        Some(st_msg) => decode_datalist_message(st_msg)?,
        None => BTreeMap::new(),
    };
    let rich_texts = match rich_text_table_id {
        Some(rt_id) => decode_rich_text_datalist(rt_id, all_objs)?,
        None => BTreeMap::new(),
    };

    let mut cells = BTreeMap::new();
    let decode_region_cell_style = |field_no: u32| -> Option<CellStyleProperties> {
        model_msg
            .get_bytes(field_no)
            .and_then(|b| decode_reference(b).ok())
            .and_then(|cid| decode_cell_style_properties_archive(cid, all_objs))
    };
    let body_cell_style = decode_region_cell_style(18);
    let header_row_cell_style = decode_region_cell_style(19);
    let header_col_cell_style = decode_region_cell_style(20);
    let footer_row_cell_style = decode_region_cell_style(21);
    let header_row_bg_rgba = header_row_cell_style.as_ref().and_then(|s| s.fill_rgba);
    let header_row_align = model_msg
        .get_bytes(25)
        .and_then(|b| decode_reference(b).ok())
        .and_then(|mut pid| {
            for _ in 0..5 {
                let m = all_objs.get(&pid).and_then(|o| o.primary_message())?;
                if let Some(a) = m
                    .get_bytes(12)
                    .and_then(|b| RawMessage::decode(b).ok())
                    .and_then(|p12| p12.get_varint(1))
                {
                    return Some(match a {
                        1 => CellAlign::Right,
                        2 => CellAlign::Center,
                        _ => CellAlign::Auto,
                    });
                }
                pid = m
                    .get_bytes(1)
                    .and_then(|b| RawMessage::decode(b).ok())
                    .and_then(|sup| sup.get_bytes(3).map(|x| x.to_vec()))
                    .and_then(|pb| decode_reference(&pb).ok())?;
            }
            None
        });
    let table_style_grid_stroke: Option<(u32, f32)> = model_msg
        .get_bytes(3)
        .and_then(|b| decode_reference(b).ok())
        .and_then(|tid| all_objs.get(&tid))
        .and_then(|o| o.primary_message())
        .and_then(|m| m.get_bytes(11))
        .and_then(|b| RawMessage::decode(b).ok())
        .and_then(|props| {
            let banding_off = props.get_varint(1) == Some(0);
            if !banding_off {
                return None;
            }
            (46u32..=53u32).find_map(|field_no| {
                props
                    .get_bytes(field_no)
                    .and_then(|sb| RawMessage::decode(sb).ok())
                    .and_then(|stroke| {
                        let w = stroke.get_f32(2).unwrap_or(0.0);
                        let c = stroke
                            .get_bytes(1)
                            .and_then(|cb| crate::RgbaColor::from_tsp_color_bytes(cb).ok())?;
                        if w >= 0.9 && c.a >= 200 && c.r <= 40 && c.g <= 40 && c.b <= 40 {
                            let rgba = ((c.r as u32) << 24)
                                | ((c.g as u32) << 16)
                                | ((c.b as u32) << 8)
                                | (c.a as u32);
                            Some((rgba, w))
                        } else {
                            None
                        }
                    })
            })
        });
    let mut ext = TableRichMetadata {
        header_cols,
        footer_rows,
        freeze_header_cols,
        row_heights_pt,
        formulas: BTreeMap::new(),
        formats: BTreeMap::new(),
        cond_rules: BTreeMap::new(),
        borders: BTreeMap::new(),
        rich_styles: BTreeMap::new(),
        typed_values: BTreeMap::new(),
        hidden_rows,
        extra_tile_ids,
        floating_pos_pt,
        legacy_style: model_msg.get_bool(95).unwrap_or(false),
    };

    for (row_base, tid) in &tile_refs {
        if let Some(tile_obj) = all_objs.get(tid) {
            if let Some(t_msg) = tile_obj.primary_message() {
                for rb in t_msg.get_all_bytes(5) {
                    decode_tile_row_into_table(
                        rb,
                        *row_base,
                        header_rows,
                        &strings,
                        &rich_texts,
                        &formula_map,
                        &format_map,
                        &cond_map,
                        &border_map,
                        &cell_style_map,
                        &mut cells,
                        &mut ext,
                    )?;
                }
            }
        }
    }

    let apply_region_style = |r: u32,
                              c: u32,
                              sp: &CellStyleProperties,
                              cells: &mut BTreeMap<(u32, u32), TableCell>,
                              ext: &mut TableRichMetadata| {
        if let Some(bg) = sp.fill_rgba {
            let entry = ext.rich_styles.entry((r, c)).or_default();
            if entry.bg_rgba.is_none() {
                entry.bg_rgba = Some(bg);
            }
        }
        if let Some(va) = sp.vert_align {
            if va != BncVertAlign::Middle {
                let entry = ext.rich_styles.entry((r, c)).or_default();
                if entry.vert_align == BncVertAlign::Middle {
                    entry.vert_align = va;
                }
            }
        }
        if sp.borders.top.is_some()
            || sp.borders.right.is_some()
            || sp.borders.bottom.is_some()
            || sp.borders.left.is_some()
        {
            let entry = ext.borders.entry((r, c)).or_default();
            merge_border_box_missing(entry, &sp.borders);
        }
        let _ = cells;
    };

    if header_rows > 0 {
        if let Some(ref sp) = header_row_cell_style {
            for r in 0..header_rows.min(rows) {
                for c in 0..cols {
                    apply_region_style(r, c, sp, &mut cells, &mut ext);
                }
            }
        }
    }
    if header_cols > 0 {
        if let Some(ref sp) = header_col_cell_style {
            for r in header_rows.min(rows)..rows {
                for c in 0..header_cols.min(cols) {
                    apply_region_style(r, c, sp, &mut cells, &mut ext);
                }
            }
        }
    }
    if footer_rows > 0 {
        if let Some(ref sp) = footer_row_cell_style {
            let start = rows.saturating_sub(footer_rows);
            for r in start..rows {
                for c in 0..cols {
                    apply_region_style(r, c, sp, &mut cells, &mut ext);
                }
            }
        }
    }
    if let Some(ref sp) = body_cell_style {
        let body_start_r = header_rows.min(rows);
        let body_end_r = rows.saturating_sub(footer_rows).max(body_start_r);
        let body_start_c = header_cols.min(cols);
        for r in body_start_r..body_end_r {
            for c in body_start_c..cols {
                apply_region_style(r, c, sp, &mut cells, &mut ext);
            }
        }
    }

    if header_rows > 0 && (header_row_bg_rgba.is_some() || header_row_align.is_some()) {
        let dark_gray_header = header_row_bg_rgba.is_some_and(|rgba| {
            let r = ((rgba >> 24) & 0xFF) as u16;
            let g = ((rgba >> 16) & 0xFF) as u16;
            let b = ((rgba >> 8) & 0xFF) as u16;
            (r + g + b) / 3 < 210
        });
        for r in 0..header_rows.min(rows) {
            for c in 0..cols {
                if let Some(bg) = header_row_bg_rgba {
                    let entry = ext.rich_styles.entry((r, c)).or_default();
                    if entry.bg_rgba.is_none() {
                        entry.bg_rgba = Some(bg);
                    }
                }
                if let Some(cell) = cells.get_mut(&(r, c)) {
                    if dark_gray_header {
                        cell.shaded = true;
                    }
                    if let Some(al) = header_row_align {
                        if al != CellAlign::Auto && cell.align == CellAlign::Auto {
                            cell.align = al;
                        }
                    }
                }
            }
        }
    }

    if let Some((rgba, width_pt)) = table_style_grid_stroke {
        let bbox = CellBorderBox::all(BorderStroke::solid(width_pt, rgba));
        for r in 0..rows {
            for c in 0..cols {
                ext.borders.entry((r, c)).or_insert(bbox);
            }
        }
    }

    Ok(Some(PagesTable {
        attachment_id,
        table_info_id: drawable_id,
        table_model_id: model_id,
        tile_id: primary_tile_id,
        string_table_id,
        anchor_utf16,
        name,
        rows,
        cols,
        header_rows,
        repeat_header_rows,
        col_widths_pt,
        default_row_height_pt,
        cells,
        ext,
    }))
}
