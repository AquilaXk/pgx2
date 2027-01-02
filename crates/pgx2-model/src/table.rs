#![forbid(unsafe_code)]

use crate::{
    ModelError, MSG_DRAWABLE_ATTACHMENT, MSG_STORAGE, MSG_TABLE_DATA_LIST, MSG_TABLE_INFO,
    MSG_TABLE_MODEL, MSG_TABLE_RICH_PAYLOAD, MSG_TABLE_TILE,
};
use pgx2_calc::{CalcValue, CellCoord};
use pgx2_contracts::{BudgetViolation, SecurityBudget};
use pgx2_table::bnc_v5::decode_bnc_v1_cell_record;
use pgx2_table::{
    combine_row_visibility, decode_conditional_style_datalist_f12_with_resolver,
    decode_control_datalist_f21_with_resolver, decode_custom_format_list_601,
    decode_format_datalist_f11, decode_formula_datalist_f6, decode_formula_datalist_f6_raw,
    decode_header_name_mgr_6366, decode_hidden_state_6204, decode_merge_region_map_f13,
    decode_table_filter_set_6220, decode_table_uid_map_6267, decompile_tsce_native_formula_archive,
    resolve_tile_row_byte_offset, BncHorizAlign, BncV5Cursor, BncVertAlign, BorderLineStyle,
    BorderStroke, CellBorderBox, CellControlKind, CellDataFormat, CellFillSpec, CellGradientStop,
    ColumnNumericSummary, ConditionalFormatRuleSet, ConditionalStylePatch, CustomFormatList,
    FormattedCellDisplay, FormulaDecompileContext, HeaderNameLookup, MergeCellRole, MergeRegion,
    NativeCellControlSpec, NativeConditionalStyle, NativeFormatSpec, PackedTableBncArchive,
    RowVisibilityBitset, TableDataInterner, TableSheetModel, TableUidMap, BNC_EMPTY_SLOT_SENTINEL,
    BNC_TILE_MAX_ROWS, BNC_TILE_OFFSET_BYTES, COLOR_FORMULA_ERROR_BADGE_RGBA,
    COLOR_NEGATIVE_RED_RGBA, MSG_TSK_CUSTOM_FORMAT_LIST, MSG_TST_HEADER_NAME_MGR,
    MSG_TST_HEADER_NAME_MGR_TILE, MSG_TST_HIDDEN_STATE_FORMULA_OWNER, MSG_TST_POPUP_MENU_MODEL,
    MSG_TST_TABLE_FILTER_SET, MSG_TST_TABLE_UID_MAP,
};
use pgx2_wire::{
    decode_reference, encode_reference, ArchiveObject, ObjectId, RawMessage, WireError,
};
use std::collections::{BTreeMap, BTreeSet};

pub const MSG_TABLE_STYLE: u32 = 6003;
pub const MSG_TABLE_CELL_STYLE: u32 = 6004;
pub const MSG_TABLE_HEADER_BUCKET: u32 = 6006;
pub const MSG_TABLE_STYLE_PRESET: u32 = 6008;
pub const MSG_TABLE_STYLE_NETWORK: u32 = 6247;
pub const MSG_TABLE_STROKE_LAYER: u32 = 6305;
pub const MSG_TABLE_STROKE_PRESET: u32 = 6306;
const MSG_TST_STROKE_LAYER_6201: u32 = 6201;
const MSG_TST_STROKE_SIDECAR_6246: u32 = 6246;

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
#[non_exhaustive]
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
#[non_exhaustive]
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
    pub fn from_value(
        value: CellValue,
        align: CellAlign,
        row_span: u16,
        col_span: u16,
        bold: bool,
        shaded: bool,
    ) -> Self {
        Self {
            value,
            align,
            row_span: row_span.max(1),
            col_span: col_span.max(1),
            bold,
            shaded,
        }
    }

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
const MAX_RICH_CELL_TABLE_ENTRIES: usize = MAX_CELL_STYLE_TABLE_ENTRIES;
const MAX_CELL_IMAGE_ENTRIES: usize = 256;
const MAX_CELL_GRADIENT_STOPS: usize = 32;

#[derive(Debug, Clone, PartialEq, Default)]
struct CellStyleExtra {
    text_wrap: Option<bool>,
    padding_pt: Option<[f32; 4]>,
    fill_spec: Option<CellFillSpec>,
}

impl CellStyleExtra {
    fn is_empty(&self) -> bool {
        self.text_wrap.is_none() && self.padding_pt.is_none() && self.fill_spec.is_none()
    }

    fn merge_override(&mut self, child: &Self) {
        if child.text_wrap.is_some() {
            self.text_wrap = child.text_wrap;
        }
        if child.padding_pt.is_some() {
            self.padding_pt = child.padding_pt;
        }
        if child.fill_spec.is_some() {
            self.fill_spec = child.fill_spec.clone();
        }
    }
}

fn decode_cell_fill_spec_from_tsd_fill(fill_bytes: &[u8]) -> Option<CellFillSpec> {
    if fill_bytes.is_empty() {
        return None;
    }
    let msg = RawMessage::decode(fill_bytes).ok()?;
    if let Some(cb) = msg.get_bytes(1) {
        let c = crate::RgbaColor::from_tsp_color_bytes(cb).ok()?;
        if c.a > 0 {
            return Some(CellFillSpec::Solid(pack_rgba_u32(c)));
        }
        return None;
    }
    if let Some(gb) = msg.get_bytes(2) {
        let gm = RawMessage::decode(gb).ok()?;
        let kind = gm.get_varint(1).unwrap_or(0);
        let opacity = gm
            .get_f32(3)
            .filter(|v| v.is_finite())
            .unwrap_or(1.0)
            .clamp(0.0, 1.0);
        let mut stops = Vec::new();
        for sb in gm
            .get_all_bytes(2)
            .into_iter()
            .take(MAX_CELL_GRADIENT_STOPS)
        {
            let Ok(sm) = RawMessage::decode(sb) else {
                continue;
            };
            let rgba = sm
                .get_bytes(1)
                .and_then(|cb| crate::RgbaColor::from_tsp_color_bytes(cb).ok())
                .map(pack_rgba_u32)
                .unwrap_or(0x0000_00FF);
            let fraction = sm.get_f32(2).filter(|v| v.is_finite()).unwrap_or(0.0);
            let inflection = sm.get_f32(3).filter(|v| v.is_finite()).unwrap_or(0.5);
            stops.push(CellGradientStop::new(fraction, rgba, inflection));
        }
        stops.sort_by(|a, b| a.fraction.total_cmp(&b.fraction));
        if stops.is_empty() {
            return None;
        }
        let transform_grad = gm.get_bytes(6).and_then(|tb| {
            let tm = RawMessage::decode(tb).ok()?;
            let sp = tm.get_bytes(1).and_then(|b| RawMessage::decode(b).ok())?;
            let ep = tm.get_bytes(2).and_then(|b| RawMessage::decode(b).ok())?;
            let sx = sp.get_f32(1)?;
            let sy = sp.get_f32(2)?;
            let ex = ep.get_f32(1)?;
            let ey = ep.get_f32(2)?;
            let (bw, bh) = tm
                .get_bytes(3)
                .and_then(|b| RawMessage::decode(b).ok())
                .and_then(|sz| Some((sz.get_f32(1)?, sz.get_f32(2)?)))
                .filter(|&(w, h)| w.is_finite() && h.is_finite() && w > 0.5 && h > 0.5)
                .unwrap_or((100.0, 100.0));
            if sx.is_finite() && sy.is_finite() && ex.is_finite() && ey.is_finite() {
                Some((sx, sy, ex, ey, bw, bh))
            } else {
                None
            }
        });
        if kind == 1 {
            let (center_x, center_y, radius_scale) =
                if let Some((sx, sy, ex, ey, bw, bh)) = transform_grad {
                    (
                        (sx / bw).clamp(0.0, 1.0),
                        (sy / bh).clamp(0.0, 1.0),
                        ((ex - sx).hypot(ey - sy) / bw.hypot(bh)).clamp(0.05, 2.0),
                    )
                } else {
                    (
                        gm.get_f32(6)
                            .filter(|v| v.is_finite())
                            .unwrap_or(0.5)
                            .clamp(0.0, 1.0),
                        gm.get_f32(7)
                            .filter(|v| v.is_finite())
                            .unwrap_or(0.5)
                            .clamp(0.0, 1.0),
                        gm.get_f32(10)
                            .filter(|v| v.is_finite())
                            .unwrap_or(0.5)
                            .clamp(0.05, 2.0),
                    )
                };
            return Some(CellFillSpec::RadialGradient {
                center_x,
                center_y,
                radius_scale,
                stops,
                opacity,
            });
        }
        let angle_deg = gm
            .get_f32(5)
            .filter(|v| v.is_finite())
            .or_else(|| {
                gm.get_bytes(5)
                    .and_then(|b| RawMessage::decode(b).ok())
                    .and_then(|am| am.get_f32(2))
                    .filter(|v| v.is_finite())
                    .map(|rad| -rad.to_degrees())
            })
            .or_else(|| {
                transform_grad.map(|(sx, sy, ex, ey, _, _)| (ey - sy).atan2(ex - sx).to_degrees())
            })
            .unwrap_or(90.0);
        return Some(CellFillSpec::LinearGradient {
            angle_deg,
            stops,
            opacity,
        });
    }
    if let Some(ib) = msg.get_bytes(3) {
        let im = RawMessage::decode(ib).ok()?;
        let data_ref_f6 = im
            .get_bytes(6)
            .and_then(|b| RawMessage::decode(b).ok())
            .and_then(|dm| dm.get_varint(1));
        let data_ref_f1 = im
            .get_bytes(1)
            .and_then(|b| RawMessage::decode(b).ok())
            .and_then(|dm| dm.get_varint(1));
        let data_id = data_ref_f6.or(data_ref_f1);
        let technique = im
            .get_varint(2)
            .or_else(|| im.get_varint(1))
            .unwrap_or(0)
            .min(4) as u8;
        let tint_rgba = im
            .get_bytes(3)
            .or_else(|| im.get_bytes(2))
            .and_then(|cb| crate::RgbaColor::from_tsp_color_bytes(cb).ok())
            .filter(|c| c.a > 0)
            .map(pack_rgba_u32);
        let fill_size_pt = im
            .get_bytes(4)
            .and_then(|sb| RawMessage::decode(sb).ok())
            .and_then(|sz| {
                let w = sz.get_f32(1)?;
                let h = sz.get_f32(2)?;
                if w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0 {
                    Some((w.min(4096.0), h.min(4096.0)))
                } else {
                    None
                }
            });
        let asset_name = if data_ref_f6.is_none() {
            im.get_str(6).ok().flatten().unwrap_or("").to_string()
        } else {
            String::new()
        };
        if data_id.is_some() || !asset_name.is_empty() || tint_rgba.is_some() {
            return Some(CellFillSpec::ImageFill {
                data_id,
                asset_name,
                technique,
                tint_rgba,
                fill_size_pt,
            });
        }
    }
    None
}

fn decode_cell_style_extra_message(props: &RawMessage) -> CellStyleExtra {
    let text_wrap = props.get_bool(2);
    let padding_pt = props.get_bytes(9).and_then(|pad_bytes| {
        let pm = RawMessage::decode(pad_bytes).ok()?;
        let l = pm.get_f32(1).filter(|v| v.is_finite() && *v >= 0.0);
        let t = pm.get_f32(2).filter(|v| v.is_finite() && *v >= 0.0);
        let r = pm.get_f32(3).filter(|v| v.is_finite() && *v >= 0.0);
        let b = pm.get_f32(4).filter(|v| v.is_finite() && *v >= 0.0);
        if l.is_some() || t.is_some() || r.is_some() || b.is_some() {
            Some([
                l.unwrap_or(4.0).min(36.0),
                t.unwrap_or(4.0).min(36.0),
                r.unwrap_or(4.0).min(36.0),
                b.unwrap_or(4.0).min(36.0),
            ])
        } else {
            None
        }
    });
    let fill_spec = props
        .get_bytes(1)
        .and_then(decode_cell_fill_spec_from_tsd_fill);
    CellStyleExtra {
        text_wrap,
        padding_pt,
        fill_spec,
    }
}

fn decode_cell_style_extra_archive(
    style_id: ObjectId,
    all_objs: &BTreeMap<ObjectId, &ArchiveObject>,
) -> Option<CellStyleExtra> {
    let mut chain: Vec<CellStyleExtra> = Vec::new();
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
                chain.push(decode_cell_style_extra_message(&props_msg));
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
    let mut resolved = CellStyleExtra::default();
    for layer in chain.iter().rev() {
        resolved.merge_override(layer);
    }
    if resolved.is_empty() {
        None
    } else {
        Some(resolved)
    }
}

fn decode_shape_style_fill_and_stroke(
    style_id: ObjectId,
    all_objs: &BTreeMap<ObjectId, &ArchiveObject>,
) -> (Option<u32>, Option<BorderStroke>) {
    let Some(obj) = all_objs.get(&style_id) else {
        return (None, None);
    };
    if obj.primary_type() != Some(crate::MSG_SHAPE_STYLE) {
        return (None, None);
    }
    let Some(props_bytes) = obj.primary_message().and_then(|m| m.get_bytes(11)) else {
        return (None, None);
    };
    let Ok(props) = RawMessage::decode(props_bytes) else {
        return (None, None);
    };
    let fill = props
        .get_bytes(1)
        .and_then(decode_cell_fill_spec_from_tsd_fill)
        .and_then(|f| f.representative_rgba());
    let stroke = props.get_bytes(2).and_then(decode_tsd_stroke_archive);
    (fill, stroke)
}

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

/// Detailed `TSD.StrokeArchive` properties including cap, join, miter limit, dash array, and double-line marker.
#[doc(hidden)]
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedTsdStroke {
    /// Core resolved `BorderStroke` (style, width, RGBA).
    pub stroke: BorderStroke,
    /// Line cap (`0` = Butt, `1` = Round, `2` = Square).
    pub cap: u8,
    /// Line join (`0` = Miter, `1` = Round, `2` = Bevel).
    pub join: u8,
    /// Miter join limit.
    pub miter_limit: f32,
    /// Decoded custom dash/gap lengths in points (bounded to 16 segments).
    pub dash_pattern_pt: Vec<f32>,
    /// Pattern phase offset in points.
    pub dash_phase_pt: f32,
    /// Whether this stroke represents a double-line border.
    pub is_double: bool,
}

const MAX_STROKE_DASH_SEGMENTS: usize = 16;

/// Decodes a `TSD.StrokeArchive` (or `SmartStrokeArchive` wrapper) into full stroke attributes.
#[doc(hidden)]
pub fn decode_tsd_stroke_archive_detailed(bytes: &[u8]) -> Option<DecodedTsdStroke> {
    let outer = RawMessage::decode(bytes).ok()?;
    let (msg, smart_name) = if outer.get_f32(2).is_none() && outer.get_bytes(6).is_none() {
        let super_msg = outer
            .get_bytes(1)
            .and_then(|sb| RawMessage::decode(sb).ok());
        let sname = outer.get_str(2).ok().flatten().map(str::to_string);
        match super_msg {
            Some(sm) => (sm, sname),
            None => (outer, None),
        }
    } else {
        let sname = outer.get_str(7).ok().flatten().map(str::to_string);
        (outer, sname)
    };

    let width_pt = msg.get_f32(2).unwrap_or(1.0);
    let cap = (msg.get_varint(3).unwrap_or(0).min(2)) as u8;
    let join = (msg.get_varint(4).unwrap_or(0).min(2)) as u8;
    let miter_limit = msg
        .get_f32(5)
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(4.0);
    let color = msg
        .get_bytes(1)
        .and_then(|cb| crate::RgbaColor::from_tsp_color_bytes(cb).ok())
        .map(pack_rgba_u32)
        .unwrap_or(0x0000_00FF);

    let is_double = smart_name
        .as_deref()
        .is_some_and(|n| n.to_ascii_lowercase().contains("double"));

    let mut dashes: Vec<f32> = Vec::new();
    let mut dash_phase_pt = 0.0f32;
    let mut style = if is_double {
        BorderLineStyle::Double
    } else {
        BorderLineStyle::Solid
    };

    if let Some(pat_bytes) = msg.get_bytes(6) {
        if let Ok(pat) = RawMessage::decode(pat_bytes) {
            dash_phase_pt = pat
                .get_f32(2)
                .filter(|v| v.is_finite() && *v >= 0.0)
                .unwrap_or(0.0);
            let declared_count = pat
                .get_varint(3)
                .map(|c| (c as usize).min(MAX_STROKE_DASH_SEGMENTS));
            for f in &pat.fields {
                if f.field_number == 4 {
                    match &f.value {
                        pgx2_wire::FieldValue::Fixed32(b) => {
                            if dashes.len() < MAX_STROKE_DASH_SEGMENTS {
                                let v = f32::from_le_bytes(*b);
                                if v.is_finite() && v >= 0.0 {
                                    dashes.push(v);
                                }
                            }
                        }
                        pgx2_wire::FieldValue::LengthDelimited(packed) => {
                            for ch in packed.as_chunks::<4>().0 {
                                if dashes.len() >= MAX_STROKE_DASH_SEGMENTS {
                                    break;
                                }
                                let v = f32::from_le_bytes(*ch);
                                if v.is_finite() && v >= 0.0 {
                                    dashes.push(v);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            if let Some(cnt) = declared_count {
                if cnt > 0 && cnt < dashes.len() {
                    dashes.truncate(cnt);
                }
            }
            match pat.get_varint(1) {
                Some(2) => {
                    return Some(DecodedTsdStroke {
                        stroke: BorderStroke::none(),
                        cap,
                        join,
                        miter_limit,
                        dash_pattern_pt: Vec::new(),
                        dash_phase_pt: 0.0,
                        is_double: false,
                    });
                }
                Some(0) => {
                    let has_positive_cycle = dashes.iter().any(|&v| v > 0.0);
                    if !has_positive_cycle {
                        return Some(DecodedTsdStroke {
                            stroke: BorderStroke::none(),
                            cap,
                            join,
                            miter_limit,
                            dash_pattern_pt: Vec::new(),
                            dash_phase_pt: 0.0,
                            is_double: false,
                        });
                    }
                    if !is_double {
                        let first_dash = dashes.first().copied().unwrap_or(0.0);
                        style = if first_dash <= (width_pt.max(0.5) * 1.5)
                            || (cap == 1 && first_dash <= width_pt.max(0.5) * 2.0)
                        {
                            BorderLineStyle::Dotted
                        } else {
                            BorderLineStyle::Dashed
                        };
                    }
                }
                _ => {
                    if !is_double {
                        style = BorderLineStyle::Solid;
                    }
                }
            }
        }
    }

    if !width_pt.is_finite() || width_pt <= 0.0 || (color & 0xFF) == 0 {
        return Some(DecodedTsdStroke {
            stroke: BorderStroke::none(),
            cap,
            join,
            miter_limit,
            dash_pattern_pt: Vec::new(),
            dash_phase_pt: 0.0,
            is_double: false,
        });
    }
    if style == BorderLineStyle::Solid && width_pt <= 0.35 {
        style = BorderLineStyle::Hairline;
    }
    Some(DecodedTsdStroke {
        stroke: BorderStroke {
            style,
            width_pt,
            rgba: color,
        },
        cap,
        join,
        miter_limit,
        dash_pattern_pt: dashes,
        dash_phase_pt,
        is_double,
    })
}

/// Decodes a `TSD.StrokeArchive` message into a [`BorderStroke`].
pub fn decode_tsd_stroke_archive(bytes: &[u8]) -> Option<BorderStroke> {
    decode_tsd_stroke_archive_detailed(bytes).map(|d| d.stroke)
}

/// Encodes a [`BorderStroke`] into a `TSD.StrokeArchive` message.
pub fn encode_tsd_stroke_archive(stroke: BorderStroke) -> Vec<u8> {
    let mut msg = RawMessage::default();
    msg.set_bytes(1, unpack_rgba_u32(stroke.rgba).to_tsp_color_bytes());
    msg.set_f32(2, stroke.width_pt);

    let mut pat = RawMessage::default();
    match stroke.style {
        BorderLineStyle::None => {
            pat.set_varint(1, 2);
        }
        BorderLineStyle::Solid | BorderLineStyle::Hairline => {
            pat.set_varint(1, 1);
        }
        BorderLineStyle::Double => {
            pat.set_varint(1, 1);
            msg.set_str(7, "double");
        }
        BorderLineStyle::Dashed => {
            pat.set_varint(1, 0);
            pat.set_varint(3, 2);
            let mut dash = Vec::with_capacity(8);
            dash.extend_from_slice(&4.0f32.to_le_bytes());
            dash.extend_from_slice(&2.0f32.to_le_bytes());
            pat.set_bytes(4, dash);
        }
        BorderLineStyle::Dotted => {
            msg.set_varint(3, 1);
            pat.set_varint(1, 0);
            pat.set_varint(3, 2);
            let mut dash = Vec::with_capacity(8);
            dash.extend_from_slice(&0.001f32.to_le_bytes());
            dash.extend_from_slice(&2.0f32.to_le_bytes());
            pat.set_bytes(4, dash);
        }
    }
    msg.set_bytes(6, pat.encode());
    msg.encode()
}

/// Decodes a `Deprecated_TableStrokeArchive` wrapper (`f1 = TSD.StrokeArchive`) or direct
/// `TSD.StrokeArchive` payload into a [`BorderStroke`].
fn decode_deprecated_table_stroke(bytes: &[u8]) -> Option<BorderStroke> {
    if bytes.is_empty() {
        return None;
    }
    if let Ok(wrap) = RawMessage::decode(bytes) {
        if let Some(inner) = wrap.get_bytes(1) {
            if let Some(st) = decode_tsd_stroke_archive(inner) {
                return Some(st);
            }
        }
    }
    decode_tsd_stroke_archive(bytes)
}

/// Decodes a single `TST.CellStylePropertiesArchive` wire message.
pub fn decode_cell_style_properties_message(props: &RawMessage) -> CellStyleProperties {
    let fill_rgba = props.get_bytes(1).and_then(|fb| {
        if fb.is_empty() {
            return Some(0u32);
        }
        RawMessage::decode(fb)
            .ok()
            .and_then(|fill| fill.get_bytes(1).map(|b| b.to_vec()))
            .and_then(|cb| crate::RgbaColor::from_tsp_color_bytes(&cb).ok())
            .filter(|c| c.a > 0)
            .map(pack_rgba_u32)
    });

    let vert_align = props.get_varint(8).map(|v| match v {
        0 | 3 => BncVertAlign::Top,
        2 => BncVertAlign::Bottom,
        _ => BncVertAlign::Middle,
    });

    let borders = CellBorderBox::from_edges(
        props
            .get_bytes(10)
            .and_then(decode_tsd_stroke_archive)
            .or_else(|| props.get_bytes(4).and_then(decode_deprecated_table_stroke)),
        props
            .get_bytes(11)
            .and_then(decode_tsd_stroke_archive)
            .or_else(|| props.get_bytes(5).and_then(decode_deprecated_table_stroke)),
        props
            .get_bytes(12)
            .and_then(decode_tsd_stroke_archive)
            .or_else(|| props.get_bytes(6).and_then(decode_deprecated_table_stroke)),
        props
            .get_bytes(13)
            .and_then(decode_tsd_stroke_archive)
            .or_else(|| props.get_bytes(7).and_then(decode_deprecated_table_stroke)),
    );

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
        msg.set_varint(8, code);
    }
    if let Some(st) = props.borders.top {
        msg.set_bytes(10, encode_tsd_stroke_archive(st));
    }
    if let Some(st) = props.borders.right {
        msg.set_bytes(11, encode_tsd_stroke_archive(st));
    }
    if let Some(st) = props.borders.bottom {
        msg.set_bytes(12, encode_tsd_stroke_archive(st));
    }
    if let Some(st) = props.borders.left {
        msg.set_bytes(13, encode_tsd_stroke_archive(st));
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
) -> (
    BTreeMap<u32, CellStyleProperties>,
    BTreeMap<u32, CellStyleExtra>,
) {
    let mut out = BTreeMap::new();
    let mut extras = BTreeMap::new();
    let Some(style_list_id) = ds_msg.get_bytes(5).and_then(|b| decode_reference(b).ok()) else {
        return (out, extras);
    };
    let Some(list_msg) = all_objs
        .get(&style_list_id)
        .and_then(|o| o.primary_message())
    else {
        return (out, extras);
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
        if let Some(extra) = decode_cell_style_extra_archive(style_id, all_objs) {
            extras.insert(key, extra);
        }
    }
    (out, extras)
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

/// Decoded text style attributes for a table region or cell (`2022` paragraph style chain).
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TableTextStyleSpec {
    pub font_family: Option<String>,
    pub font_size_pt: Option<f32>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub fg_rgba: Option<u32>,
    pub align: Option<CellAlign>,
    pub explicit_left: bool,
}

impl TableTextStyleSpec {
    fn merge_override(&mut self, child: &Self) {
        if child.font_family.is_some() {
            self.font_family = child.font_family.clone();
        }
        if child.font_size_pt.is_some() {
            self.font_size_pt = child.font_size_pt;
        }
        if child.bold.is_some() {
            self.bold = child.bold;
        }
        if child.italic.is_some() {
            self.italic = child.italic;
        }
        if child.fg_rgba.is_some() {
            self.fg_rgba = child.fg_rgba;
        }
        if child.align.is_some() || child.explicit_left {
            self.align = child.align;
            self.explicit_left = child.explicit_left;
        }
    }
}

/// Decoded `TST.TableStylePropertiesArchive` (`6003.f11`) banding and grid strokes.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TableStyleProperties {
    pub alternating_rows_enabled: Option<bool>,
    pub alternating_row_fill_rgba: Option<u32>,
    pub body_h_stroke: Option<BorderStroke>,
    pub body_v_stroke: Option<BorderStroke>,
    pub header_row_h_stroke: Option<BorderStroke>,
    pub header_row_v_stroke: Option<BorderStroke>,
    pub header_col_h_stroke: Option<BorderStroke>,
    pub header_col_v_stroke: Option<BorderStroke>,
    pub footer_row_h_stroke: Option<BorderStroke>,
    pub footer_row_v_stroke: Option<BorderStroke>,
    pub table_outline_stroke: Option<BorderStroke>,
    pub(crate) header_row_separator_stroke: Option<BorderStroke>,
    pub(crate) header_row_border_stroke: Option<BorderStroke>,
    pub(crate) header_col_border_stroke: Option<BorderStroke>,
    pub(crate) header_col_separator_stroke: Option<BorderStroke>,
    pub(crate) footer_row_separator_stroke: Option<BorderStroke>,
    pub(crate) footer_row_border_stroke: Option<BorderStroke>,
    pub(crate) body_h_border_stroke: Option<BorderStroke>,
    pub(crate) body_v_border_stroke: Option<BorderStroke>,
    pub(crate) v_strokes_visible: Option<bool>,
    pub(crate) h_strokes_visible: Option<bool>,
    pub(crate) hr_separator_visible: Option<bool>,
    pub(crate) hc_separator_visible: Option<bool>,
    pub(crate) footer_separator_visible: Option<bool>,
    pub(crate) table_border_visible: Option<bool>,
    pub(crate) table_header_border_visible: Option<bool>,
    pub(crate) hc_divider_visible: Option<bool>,
    pub(crate) hr_divider_visible: Option<bool>,
    pub(crate) footer_divider_visible: Option<bool>,
}

impl TableStyleProperties {
    fn merge_override(&mut self, child: &Self) {
        macro_rules! ov {
            ($field:ident) => {
                if child.$field.is_some() {
                    self.$field = child.$field;
                }
            };
        }
        ov!(alternating_rows_enabled);
        ov!(alternating_row_fill_rgba);
        ov!(body_h_stroke);
        ov!(body_v_stroke);
        ov!(header_row_h_stroke);
        ov!(header_row_v_stroke);
        ov!(header_col_h_stroke);
        ov!(header_col_v_stroke);
        ov!(footer_row_h_stroke);
        ov!(footer_row_v_stroke);
        ov!(table_outline_stroke);
        ov!(header_row_separator_stroke);
        ov!(header_row_border_stroke);
        ov!(header_col_border_stroke);
        ov!(header_col_separator_stroke);
        ov!(footer_row_separator_stroke);
        ov!(footer_row_border_stroke);
        ov!(body_h_border_stroke);
        ov!(body_v_border_stroke);
        ov!(v_strokes_visible);
        ov!(h_strokes_visible);
        ov!(hr_separator_visible);
        ov!(hc_separator_visible);
        ov!(footer_separator_visible);
        ov!(table_border_visible);
        ov!(table_header_border_visible);
        ov!(hc_divider_visible);
        ov!(hr_divider_visible);
        ov!(footer_divider_visible);
    }
}

/// Styled inline text run inside a rich-text table cell paragraph (`TST.TableRichPayloadArchive` -> `TSWP.StorageArchive`).
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TableCellRichRun {
    pub text: String,
    pub font_family: Option<String>,
    pub font_size_pt: Option<f32>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub fg_rgba: Option<u32>,
    pub capitalization: crate::TextCapitalization,
    pub tracking_em: Option<f32>,
}

/// Styled paragraph inside a rich-text table cell (`TST.TableRichPayloadArchive` -> `TSWP.StorageArchive`).
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TableCellRichParagraph {
    pub runs: Vec<TableCellRichRun>,
    pub space_before_pt: f32,
    pub space_after_pt: f32,
    pub line_spacing_mult: Option<f32>,
    pub align: Option<CellAlign>,
}

/// Local-space vector path verb for a table-cell inline image clip mask (`TSD.MaskArchive`).
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TableCellMaskVerb {
    MoveTo(f32, f32),
    LineTo(f32, f32),
    CubicTo(f32, f32, f32, f32, f32, f32),
    Close,
}

/// Inline image (and optional clip mask) anchored inside a table cell's `TSWP.StorageArchive`.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct TableCellInlineImage {
    pub data_id: u64,
    pub asset_name: String,
    pub width_pt: f32,
    pub height_pt: f32,
    pub mask_verbs: Vec<TableCellMaskVerb>,
}

/// Decoded `TST.TableStyleNetworkArchive` (`6247` / `6008`) bundle.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TableStyleNetwork {
    pub body_text: Option<TableTextStyleSpec>,
    pub header_row_text: Option<TableTextStyleSpec>,
    pub header_col_text: Option<TableTextStyleSpec>,
    pub footer_row_text: Option<TableTextStyleSpec>,
    pub body_cell: Option<CellStyleProperties>,
    pub header_row_cell: Option<CellStyleProperties>,
    pub header_col_cell: Option<CellStyleProperties>,
    pub footer_row_cell: Option<CellStyleProperties>,
    pub table_style: Option<TableStyleProperties>,
    pub body_cell_padding: Option<[f32; 4]>,
    pub header_row_cell_padding: Option<[f32; 4]>,
    pub header_col_cell_padding: Option<[f32; 4]>,
    pub footer_row_cell_padding: Option<[f32; 4]>,
    pub body_cell_text_wrap: Option<bool>,
    pub header_row_cell_text_wrap: Option<bool>,
    pub header_col_cell_text_wrap: Option<bool>,
    pub footer_row_cell_text_wrap: Option<bool>,
    pub body_cell_fill_spec: Option<CellFillSpec>,
    pub header_row_cell_fill_spec: Option<CellFillSpec>,
    pub header_col_cell_fill_spec: Option<CellFillSpec>,
    pub footer_row_cell_fill_spec: Option<CellFillSpec>,
    pub cell_text_wraps: BTreeMap<(u32, u32), bool>,
    pub cell_paddings: BTreeMap<(u32, u32), [f32; 4]>,
    pub cell_fill_specs: BTreeMap<(u32, u32), CellFillSpec>,
    pub table_name_text_style: Option<TableTextStyleSpec>,
    pub table_name_fill_rgba: Option<u32>,
    pub table_name_stroke: Option<BorderStroke>,
    pub rich_paragraphs: BTreeMap<(u32, u32), Vec<TableCellRichParagraph>>,
    pub cell_images: BTreeMap<(u32, u32), TableCellInlineImage>,
}

fn decode_cell_style_padding_archive(
    style_id: ObjectId,
    all_objs: &BTreeMap<ObjectId, &ArchiveObject>,
) -> Option<[f32; 4]> {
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
                if let Some(pad_bytes) = props_msg.get_bytes(9) {
                    if let Ok(pm) = RawMessage::decode(pad_bytes) {
                        let l = pm.get_f32(1).filter(|v| v.is_finite() && *v >= 0.0);
                        let t = pm.get_f32(2).filter(|v| v.is_finite() && *v >= 0.0);
                        let r = pm.get_f32(3).filter(|v| v.is_finite() && *v >= 0.0);
                        let b = pm.get_f32(4).filter(|v| v.is_finite() && *v >= 0.0);
                        if l.is_some() || t.is_some() || r.is_some() || b.is_some() {
                            return Some([
                                l.unwrap_or(4.0).min(36.0),
                                t.unwrap_or(4.0).min(36.0),
                                r.unwrap_or(4.0).min(36.0),
                                b.unwrap_or(4.0).min(36.0),
                            ]);
                        }
                    }
                }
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
    None
}

/// Complete resolved visual styling for a single table cell.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedTableCellVisual {
    pub bg_rgba: Option<u32>,
    pub fg_rgba: Option<u32>,
    pub font_family: String,
    pub font_size_pt: f32,
    pub bold: bool,
    pub italic: bool,
    pub align: CellAlign,
    pub explicit_left: bool,
    pub vert_align: BncVertAlign,
    pub borders: CellBorderBox,
    pub row_span: u16,
    pub col_span: u16,
    pub padding_pt: [f32; 4],
    pub text_wrap: bool,
    pub fill_spec: Option<CellFillSpec>,
    pub cell_control: Option<NativeCellControlSpec>,
    pub has_formula_error_badge: bool,
    pub formula_error_message: Option<String>,
    pub is_header_row: bool,
    pub is_header_col: bool,
    pub is_footer_row: bool,
    pub legacy_style: bool,
    pub rich_paragraphs: Vec<TableCellRichParagraph>,
    pub cell_image: Option<TableCellInlineImage>,
}

fn decode_para_text_style_chain(
    style_id: ObjectId,
    all_objs: &BTreeMap<ObjectId, &ArchiveObject>,
) -> Option<TableTextStyleSpec> {
    let mut chain: Vec<TableTextStyleSpec> = Vec::new();
    let mut visited: Vec<ObjectId> = Vec::new();
    let mut cur = style_id;
    for _ in 0..MAX_CELL_STYLE_INHERITANCE_DEPTH {
        if visited.contains(&cur) {
            break;
        }
        visited.push(cur);
        let Some(msg) = all_objs.get(&cur).and_then(|o| o.primary_message()) else {
            break;
        };
        let mut layer = TableTextStyleSpec::default();
        if let Some(cb) = msg.get_bytes(11) {
            if let Ok(cm) = RawMessage::decode(cb) {
                if let Some(sz) = cm.get_f32(3) {
                    if sz.is_finite() && sz > 1.0 && sz < 200.0 {
                        layer.font_size_pt = Some(sz);
                    }
                }
                if let Ok(Some(fname)) = cm.get_str(5) {
                    if !fname.is_empty() {
                        layer.font_family = Some(fname.to_string());
                        if fname.contains("Bold") {
                            layer.bold = Some(true);
                        }
                        if fname.contains("Italic") || fname.contains("Oblique") {
                            layer.italic = Some(true);
                        }
                    }
                }
                if let Some(b) = cm.get_bool(1) {
                    layer.bold = Some(b);
                }
                if let Some(it) = cm.get_bool(2) {
                    layer.italic = Some(it);
                }
                if let Some(col_b) = cm.get_bytes(7) {
                    if !col_b.is_empty() {
                        if let Ok(c) = crate::RgbaColor::from_tsp_color_bytes(col_b) {
                            layer.fg_rgba = Some(pack_rgba_u32(c));
                        }
                    }
                }
            }
        }
        if let Some(pb) = msg.get_bytes(12) {
            if let Ok(pm) = RawMessage::decode(pb) {
                if let Some(a) = pm.get_varint(1) {
                    match a {
                        0 => {
                            layer.align = Some(CellAlign::Auto);
                            layer.explicit_left = true;
                        }
                        1 => layer.align = Some(CellAlign::Right),
                        2 => layer.align = Some(CellAlign::Center),
                        _ => layer.align = Some(CellAlign::Auto),
                    }
                }
            }
        }
        chain.push(layer);
        let next_parent = msg
            .get_bytes(1)
            .and_then(|b| RawMessage::decode(b).ok())
            .and_then(|sup| sup.get_bytes(3).map(|x| x.to_vec()))
            .and_then(|pb| decode_reference(&pb).ok());
        match next_parent {
            Some(pid) => cur = pid,
            None => break,
        }
    }
    if chain.is_empty() {
        return None;
    }
    let mut resolved = TableTextStyleSpec::default();
    for layer in chain.iter().rev() {
        resolved.merge_override(layer);
    }
    Some(resolved)
}

fn decode_table_style_props_6003(
    style_id: ObjectId,
    all_objs: &BTreeMap<ObjectId, &ArchiveObject>,
) -> Option<TableStyleProperties> {
    let mut chain: Vec<TableStyleProperties> = Vec::new();
    let mut visited: Vec<ObjectId> = Vec::new();
    let mut cur = style_id;
    for _ in 0..MAX_CELL_STYLE_INHERITANCE_DEPTH {
        if visited.contains(&cur) {
            break;
        }
        visited.push(cur);
        let Some(msg) = all_objs.get(&cur).and_then(|o| o.primary_message()) else {
            break;
        };
        if let Some(pb) = msg.get_bytes(11) {
            if let Ok(props) = RawMessage::decode(pb) {
                let mut layer = TableStyleProperties::default();
                if let Some(band) = props.get_varint(1) {
                    layer.alternating_rows_enabled = Some(band != 0);
                }
                if let Some(fb) = props.get_bytes(2) {
                    if let Ok(fm) = RawMessage::decode(fb) {
                        if let Some(cb) = fm.get_bytes(1) {
                            if let Ok(c) = crate::RgbaColor::from_tsp_color_bytes(cb) {
                                if c.a > 0 {
                                    layer.alternating_row_fill_rgba = Some(pack_rgba_u32(c));
                                }
                            }
                        }
                    }
                }
                layer.v_strokes_visible = props.get_varint(33).map(|v| v != 0);
                layer.h_strokes_visible = props.get_varint(34).map(|v| v != 0);
                layer.hr_separator_visible = props.get_varint(35).map(|v| v != 0);
                layer.hc_separator_visible = props.get_varint(36).map(|v| v != 0);
                layer.footer_separator_visible = props.get_varint(37).map(|v| v != 0);
                layer.table_border_visible = props.get_varint(38).map(|v| v != 0);
                layer.table_header_border_visible = props.get_varint(39).map(|v| v != 0);
                layer.hc_divider_visible = props.get_varint(42).map(|v| v != 0);
                layer.hr_divider_visible = props.get_varint(43).map(|v| v != 0);
                layer.footer_divider_visible = props.get_varint(44).map(|v| v != 0);

                layer.header_row_separator_stroke =
                    props.get_bytes(46).and_then(decode_tsd_stroke_archive);
                layer.header_row_border_stroke =
                    props.get_bytes(47).and_then(decode_tsd_stroke_archive);
                layer.header_row_h_stroke = props.get_bytes(48).and_then(decode_tsd_stroke_archive);
                layer.header_row_v_stroke = props.get_bytes(49).and_then(decode_tsd_stroke_archive);
                layer.header_col_border_stroke =
                    props.get_bytes(50).and_then(decode_tsd_stroke_archive);
                layer.header_col_separator_stroke =
                    props.get_bytes(51).and_then(decode_tsd_stroke_archive);
                layer.header_col_h_stroke = props.get_bytes(52).and_then(decode_tsd_stroke_archive);
                layer.header_col_v_stroke = props.get_bytes(53).and_then(decode_tsd_stroke_archive);
                layer.footer_row_separator_stroke =
                    props.get_bytes(54).and_then(decode_tsd_stroke_archive);
                layer.footer_row_border_stroke =
                    props.get_bytes(55).and_then(decode_tsd_stroke_archive);
                layer.footer_row_h_stroke = props.get_bytes(56).and_then(decode_tsd_stroke_archive);
                layer.footer_row_v_stroke = props.get_bytes(57).and_then(decode_tsd_stroke_archive);
                layer.body_h_border_stroke =
                    props.get_bytes(58).and_then(decode_tsd_stroke_archive);
                layer.body_v_border_stroke =
                    props.get_bytes(59).and_then(decode_tsd_stroke_archive);
                layer.body_h_stroke = props
                    .get_bytes(60)
                    .or_else(|| props.get_bytes(58))
                    .and_then(decode_tsd_stroke_archive);
                layer.body_v_stroke = props
                    .get_bytes(61)
                    .or_else(|| props.get_bytes(59))
                    .and_then(decode_tsd_stroke_archive);
                layer.table_outline_stroke = props
                    .get_bytes(58)
                    .or_else(|| props.get_bytes(59))
                    .or_else(|| props.get_bytes(47))
                    .and_then(decode_tsd_stroke_archive);
                chain.push(layer);
            }
        }
        let next_parent = msg
            .get_bytes(1)
            .and_then(|b| RawMessage::decode(b).ok())
            .and_then(|sup| sup.get_bytes(3).map(|x| x.to_vec()))
            .and_then(|pb| decode_reference(&pb).ok());
        match next_parent {
            Some(pid) => cur = pid,
            None => break,
        }
    }
    if chain.is_empty() {
        return None;
    }
    let mut resolved = TableStyleProperties::default();
    for layer in chain.iter().rev() {
        resolved.merge_override(layer);
    }
    Some(resolved)
}

/// Decodes a `TST.TableStyleNetworkArchive` (`6247`) or `TST.TableStylePresetArchive` (`6008`).
#[doc(hidden)]
pub fn decode_table_style_network(
    obj_id: ObjectId,
    all_objs: &BTreeMap<ObjectId, &ArchiveObject>,
) -> Option<TableStyleNetwork> {
    let obj = all_objs.get(&obj_id)?;
    let net_msg = if obj.primary_type() == Some(MSG_TABLE_STYLE_PRESET) {
        let pm = obj.primary_message()?;
        let nid = pm.get_bytes(3).and_then(|b| decode_reference(b).ok())?;
        all_objs.get(&nid)?.primary_message()?
    } else if obj.primary_type() == Some(MSG_TABLE_STYLE_NETWORK) {
        obj.primary_message()?
    } else {
        return None;
    };
    let read_text = |f: u32| -> Option<TableTextStyleSpec> {
        let sid = net_msg
            .get_bytes(f)
            .and_then(|b| decode_reference(b).ok())?;
        decode_para_text_style_chain(sid, all_objs)
    };
    let read_cell = |f: u32| -> Option<CellStyleProperties> {
        let sid = net_msg
            .get_bytes(f)
            .and_then(|b| decode_reference(b).ok())?;
        decode_cell_style_properties_archive(sid, all_objs)
    };
    let read_cell_pad = |f: u32| -> Option<[f32; 4]> {
        let sid = net_msg
            .get_bytes(f)
            .and_then(|b| decode_reference(b).ok())?;
        decode_cell_style_padding_archive(sid, all_objs)
    };
    let read_cell_extra = |f: u32| -> Option<CellStyleExtra> {
        let sid = net_msg
            .get_bytes(f)
            .and_then(|b| decode_reference(b).ok())?;
        decode_cell_style_extra_archive(sid, all_objs)
    };
    let table_style = net_msg
        .get_bytes(9)
        .and_then(|b| decode_reference(b).ok())
        .and_then(|tid| decode_table_style_props_6003(tid, all_objs));
    let body_extra = read_cell_extra(5);
    let hr_extra = read_cell_extra(6);
    let hc_extra = read_cell_extra(7);
    let ft_extra = read_cell_extra(8);
    let (title_fill, title_stroke) = net_msg
        .get_bytes(11)
        .and_then(|b| decode_reference(b).ok())
        .map(|sid| decode_shape_style_fill_and_stroke(sid, all_objs))
        .unwrap_or((None, None));
    Some(TableStyleNetwork {
        body_text: read_text(1),
        header_row_text: read_text(2),
        header_col_text: read_text(3),
        footer_row_text: read_text(4),
        body_cell: read_cell(5),
        header_row_cell: read_cell(6),
        header_col_cell: read_cell(7),
        footer_row_cell: read_cell(8),
        table_style,
        body_cell_padding: body_extra
            .as_ref()
            .and_then(|e| e.padding_pt)
            .or_else(|| read_cell_pad(5)),
        header_row_cell_padding: hr_extra
            .as_ref()
            .and_then(|e| e.padding_pt)
            .or_else(|| read_cell_pad(6)),
        header_col_cell_padding: hc_extra
            .as_ref()
            .and_then(|e| e.padding_pt)
            .or_else(|| read_cell_pad(7)),
        footer_row_cell_padding: ft_extra
            .as_ref()
            .and_then(|e| e.padding_pt)
            .or_else(|| read_cell_pad(8)),
        body_cell_text_wrap: body_extra.as_ref().and_then(|e| e.text_wrap),
        header_row_cell_text_wrap: hr_extra.as_ref().and_then(|e| e.text_wrap),
        header_col_cell_text_wrap: hc_extra.as_ref().and_then(|e| e.text_wrap),
        footer_row_cell_text_wrap: ft_extra.as_ref().and_then(|e| e.text_wrap),
        body_cell_fill_spec: body_extra.and_then(|e| e.fill_spec),
        header_row_cell_fill_spec: hr_extra.and_then(|e| e.fill_spec),
        header_col_cell_fill_spec: hc_extra.and_then(|e| e.fill_spec),
        footer_row_cell_fill_spec: ft_extra.and_then(|e| e.fill_spec),
        cell_text_wraps: BTreeMap::new(),
        cell_paddings: BTreeMap::new(),
        cell_fill_specs: BTreeMap::new(),
        table_name_text_style: read_text(10),
        table_name_fill_rgba: title_fill,
        table_name_stroke: title_stroke,
        rich_paragraphs: BTreeMap::new(),
        cell_images: BTreeMap::new(),
    })
}

fn decode_text_style_table_f7(
    ds_msg: &RawMessage,
    all_objs: &BTreeMap<ObjectId, &ArchiveObject>,
) -> BTreeMap<u32, TableTextStyleSpec> {
    let mut out = BTreeMap::new();
    let list_id_opt = ds_msg
        .get_bytes(7)
        .and_then(|b| decode_reference(b).ok())
        .or_else(|| ds_msg.get_bytes(5).and_then(|b| decode_reference(b).ok()));
    let Some(list_id) = list_id_opt else {
        return out;
    };
    let Some(list_msg) = all_objs.get(&list_id).and_then(|o| o.primary_message()) else {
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
        let Some(style_id) = ent
            .get_bytes(4)
            .or_else(|| ent.get_bytes(5))
            .and_then(|b| decode_reference(b).ok())
        else {
            continue;
        };
        if all_objs.get(&style_id).and_then(|o| o.primary_type()) != Some(crate::MSG_PARA_STYLE) {
            continue;
        }
        if let Some(spec) = decode_para_text_style_chain(style_id, all_objs) {
            out.insert(key, spec);
        }
    }
    out
}

/// Shared horizontal/vertical gridline edge table resolving `TST.StrokeSidecarArchive`
/// conflicts by highest signed `order` under `SecurityBudget` bounds.
struct SharedBorderEdgeGrid {
    rows: usize,
    cols: usize,
    h_edges: Vec<Option<(BorderStroke, i32, u8)>>,
    v_edges: Vec<Option<(BorderStroke, i32, u8)>>,
}

impl SharedBorderEdgeGrid {
    fn new_bounded(rows: u32, cols: u32, budget: &SecurityBudget) -> Option<Self> {
        if rows == 0 || cols == 0 {
            return None;
        }
        budget.check_table_cells(rows, cols).ok()?;
        let r = rows as usize;
        let c = cols as usize;
        let h_len = r.checked_add(1)?.checked_mul(c)?;
        let v_len = r.checked_mul(c.checked_add(1)?)?;
        let edge_limit = budget.max_table_cells().saturating_mul(2).max(16);
        if h_len > edge_limit || v_len > edge_limit {
            return None;
        }
        Some(Self {
            rows: r,
            cols: c,
            h_edges: vec![None; h_len],
            v_edges: vec![None; v_len],
        })
    }

    #[inline]
    fn set_horizontal(
        &mut self,
        h_line: usize,
        col: usize,
        stroke: BorderStroke,
        order: i32,
        side_mask: u8,
    ) {
        if h_line <= self.rows && col < self.cols {
            let slot = &mut self.h_edges[h_line * self.cols + col];
            match *slot {
                Some((prev_st, prev_ord, prev_mask)) => {
                    let mask = prev_mask | side_mask;
                    if order >= prev_ord {
                        *slot = Some((stroke, order, mask));
                    } else {
                        *slot = Some((prev_st, prev_ord, mask));
                    }
                }
                None => {
                    *slot = Some((stroke, order, side_mask));
                }
            }
        }
    }

    #[inline]
    fn set_vertical(
        &mut self,
        row: usize,
        v_line: usize,
        stroke: BorderStroke,
        order: i32,
        side_mask: u8,
    ) {
        if row < self.rows && v_line <= self.cols {
            let stride = self.cols + 1;
            let slot = &mut self.v_edges[row * stride + v_line];
            match *slot {
                Some((prev_st, prev_ord, prev_mask)) => {
                    let mask = prev_mask | side_mask;
                    if order >= prev_ord {
                        *slot = Some((stroke, order, mask));
                    } else {
                        *slot = Some((prev_st, prev_ord, mask));
                    }
                }
                None => {
                    *slot = Some((stroke, order, side_mask));
                }
            }
        }
    }

    fn materialize_into_borders(&self, borders: &mut BTreeMap<(u32, u32), CellBorderBox>) {
        for h_line in 0..=self.rows {
            let base = h_line * self.cols;
            for c in 0..self.cols {
                if let Some((st, _, mask)) = self.h_edges[base + c] {
                    let c_u32 = c as u32;
                    let mirror_both = st.style == BorderLineStyle::None || mask == 0b11;
                    if h_line < self.rows && (mirror_both || (mask & 0b01) != 0) {
                        borders.entry((h_line as u32, c_u32)).or_default().top = Some(st);
                    }
                    if h_line > 0 && (mirror_both || (mask & 0b10) != 0) {
                        borders
                            .entry(((h_line - 1) as u32, c_u32))
                            .or_default()
                            .bottom = Some(st);
                    }
                }
            }
        }
        let v_stride = self.cols + 1;
        for r in 0..self.rows {
            let r_u32 = r as u32;
            let base = r * v_stride;
            for v_line in 0..=self.cols {
                if let Some((st, _, mask)) = self.v_edges[base + v_line] {
                    let mirror_both = st.style == BorderLineStyle::None || mask == 0b11;
                    if v_line < self.cols && (mirror_both || (mask & 0b01) != 0) {
                        borders.entry((r_u32, v_line as u32)).or_default().left = Some(st);
                    }
                    if v_line > 0 && (mirror_both || (mask & 0b10) != 0) {
                        borders
                            .entry((r_u32, (v_line - 1) as u32))
                            .or_default()
                            .right = Some(st);
                    }
                }
            }
        }
    }
}

fn decode_stroke_layers_into_borders(
    model_msg: &RawMessage,
    rows: u32,
    cols: u32,
    all_objs: &BTreeMap<ObjectId, &ArchiveObject>,
    budget: &SecurityBudget,
    borders: &mut BTreeMap<(u32, u32), CellBorderBox>,
) {
    let Some(mut grid) = SharedBorderEdgeGrid::new_bounded(rows, cols, budget) else {
        return;
    };

    if let Some(sc_ref) = model_msg.get_bytes(49) {
        if let Ok(sc_id) = decode_reference(sc_ref) {
            if let Some(sc_obj) = all_objs.get(&sc_id) {
                if matches!(
                    sc_obj.primary_type(),
                    Some(MSG_TST_STROKE_SIDECAR_6246 | MSG_TABLE_STROKE_LAYER)
                ) {
                    if let Some(sc_msg) = sc_obj.primary_message() {
                        const MAX_SIDECAR_RUNS: usize = 65_536;
                        let max_sidecar_cells = budget.max_table_cells().saturating_mul(2);
                        let mut visited_layers: BTreeSet<(u8, ObjectId)> = BTreeSet::new();
                        let mut total_runs = 0usize;
                        let mut total_cells = 0usize;
                        'sidecar: for (side_field, side_idx, is_col_layer) in [
                            (4u32, 3u8, true),
                            (5u32, 1u8, true),
                            (6u32, 0u8, false),
                            (7u32, 2u8, false),
                        ] {
                            let (rc_limit, span_limit) = if is_col_layer {
                                (cols, rows)
                            } else {
                                (rows, cols)
                            };
                            for lref in sc_msg.get_all_bytes(side_field).into_iter().take(4_096) {
                                let Ok(lid) = decode_reference(lref) else {
                                    continue;
                                };
                                if !visited_layers.insert((side_idx, lid)) {
                                    continue;
                                }
                                let Some(lobj) = all_objs.get(&lid) else {
                                    continue;
                                };
                                if !matches!(
                                    lobj.primary_type(),
                                    Some(MSG_TST_STROKE_LAYER_6201 | MSG_TABLE_STROKE_LAYER | 6306)
                                ) {
                                    continue;
                                }
                                let Some(lmsg) = lobj.primary_message() else {
                                    continue;
                                };
                                let Ok(rc_idx) = u32::try_from(lmsg.get_varint(1).unwrap_or(0))
                                else {
                                    continue;
                                };
                                if rc_idx >= rc_limit {
                                    continue;
                                }
                                for run_b in lmsg.get_all_bytes(2).into_iter().take(4_096) {
                                    total_runs += 1;
                                    if total_runs > MAX_SIDECAR_RUNS {
                                        break 'sidecar;
                                    }
                                    let Ok(run) = RawMessage::decode(run_b) else {
                                        continue;
                                    };
                                    let Ok(origin) = u32::try_from(run.get_varint(1).unwrap_or(0))
                                    else {
                                        continue;
                                    };
                                    if origin >= span_limit {
                                        continue;
                                    }
                                    let Ok(len) = u32::try_from(run.get_varint(2).unwrap_or(0))
                                    else {
                                        continue;
                                    };
                                    let Some(st) =
                                        run.get_bytes(3).and_then(decode_tsd_stroke_archive)
                                    else {
                                        continue;
                                    };
                                    let order = run.get_varint(4).unwrap_or(0) as i32;
                                    let max_off = len.min(span_limit - origin).min(4_096);
                                    for off in 0..max_off {
                                        total_cells += 1;
                                        if total_cells > max_sidecar_cells {
                                            break 'sidecar;
                                        }
                                        let idx = (origin + off) as usize;
                                        let rc = rc_idx as usize;
                                        match side_idx {
                                            0 => grid.set_horizontal(rc, idx, st, order, 0b01),
                                            2 => grid.set_horizontal(rc + 1, idx, st, order, 0b10),
                                            3 => grid.set_vertical(idx, rc, st, order, 0b01),
                                            _ => grid.set_vertical(idx, rc + 1, st, order, 0b10),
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

    grid.materialize_into_borders(borders);

    let mut layer_ids: Vec<ObjectId> = Vec::new();
    for f in &model_msg.fields {
        if matches!(f.field_number, 38..=45 | 60..=66) {
            if let pgx2_wire::FieldValue::LengthDelimited(b) = &f.value {
                if let Ok(oid) = decode_reference(b) {
                    if let Some(o) = all_objs.get(&oid) {
                        if matches!(
                            o.primary_type(),
                            Some(
                                MSG_TABLE_STROKE_LAYER
                                    | MSG_TABLE_STROKE_PRESET
                                    | MSG_TST_STROKE_LAYER_6201
                            )
                        ) {
                            layer_ids.push(oid);
                        }
                    }
                }
            }
        }
    }
    for lid in layer_ids {
        let Some(obj) = all_objs.get(&lid) else {
            continue;
        };
        let Some(msg) = obj.primary_message() else {
            continue;
        };
        let row_col_idx = msg.get_varint(1).unwrap_or(0) as u32;
        for run_b in msg.get_all_bytes(2).into_iter().take(4_096) {
            let Ok(run) = RawMessage::decode(run_b) else {
                continue;
            };
            let start = run.get_varint(1).unwrap_or(0) as u32;
            let len = run.get_varint(2).unwrap_or(0) as u32;
            let Some(st) = run.get_bytes(3).and_then(decode_tsd_stroke_archive) else {
                continue;
            };
            let is_vert = run.get_varint(4).unwrap_or(0) == 1;
            for offset in 0..len.min(512) {
                let idx = start.saturating_add(offset);
                if is_vert {
                    let r = idx;
                    let c = row_col_idx;
                    if r < rows && c < cols {
                        let entry = borders.entry((r, c)).or_default();
                        if entry.left.is_none() {
                            entry.left = Some(st);
                        }
                        if c > 0 {
                            let prev = borders.entry((r, c - 1)).or_default();
                            if prev.right.is_none() {
                                prev.right = Some(st);
                            }
                        }
                    }
                } else {
                    let r = row_col_idx;
                    let c = idx;
                    if r < rows && c < cols {
                        let entry = borders.entry((r, c)).or_default();
                        if entry.top.is_none() {
                            entry.top = Some(st);
                        }
                        if r > 0 {
                            let prev = borders.entry((r - 1, c)).or_default();
                            if prev.bottom.is_none() {
                                prev.bottom = Some(st);
                            }
                        }
                    }
                }
            }
        }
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
    #[doc(hidden)]
    pub hidden_cols: Vec<u32>,
    pub extra_tile_ids: Vec<ObjectId>,
    pub floating_pos_pt: Option<(u32, f32, f32)>,
    pub legacy_style: bool,
    #[doc(hidden)]
    pub style_network: Option<Box<TableStyleNetwork>>,
    #[doc(hidden)]
    pub cell_text_styles: BTreeMap<(u32, u32), TableTextStyleSpec>,
    /// Whether the table title caption (`TST.TableModelArchive.f22`) is enabled.
    #[doc(hidden)]
    pub title_enabled: bool,
    /// Whether the table title border (`TST.TableModelArchive.f30`) is enabled.
    #[doc(hidden)]
    pub title_border_enabled: bool,
    /// Explicit table title height in points (`TST.TableModelArchive.f33`).
    #[doc(hidden)]
    pub title_height_pt: f32,
    /// Decoded paragraph/character style for the table title (`f37`/`f23`/`6247.f10`).
    #[doc(hidden)]
    pub title_text_style: Option<TableTextStyleSpec>,
    /// Decoded `DataStore.f21` cell control widgets (`TST.CellSpecArchive` + `6206`).
    #[doc(hidden)]
    pub cell_controls: BTreeMap<(u32, u32), NativeCellControlSpec>,
    /// Cells carrying a formula evaluation error (`BNC_NATIVE_FLAG_FORMULA_ERROR` or `CalcValue::Error`).
    #[doc(hidden)]
    pub formula_error_cells: BTreeMap<(u32, u32), String>,
    /// Native `TSK.FormatStructArchive` specs preserving negative-red accounting and custom rules.
    #[doc(hidden)]
    pub native_formats: BTreeMap<(u32, u32), NativeFormatSpec>,
    /// `true` when decoded from an unmodified native archive rather than a synthetic `pgx2-table-*` archive.
    #[doc(hidden)]
    pub is_native_archive: bool,
}

#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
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
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        attachment_id: ObjectId,
        table_info_id: ObjectId,
        table_model_id: ObjectId,
        tile_id: ObjectId,
        string_table_id: ObjectId,
        anchor_utf16: u32,
        name: impl Into<String>,
        rows: u32,
        cols: u32,
    ) -> Self {
        Self {
            attachment_id,
            table_info_id,
            table_model_id,
            tile_id,
            string_table_id,
            anchor_utf16,
            name: name.into(),
            rows,
            cols,
            header_rows: 1.min(rows),
            repeat_header_rows: true,
            col_widths_pt: vec![120.0; cols as usize],
            default_row_height_pt: 22.0,
            cells: BTreeMap::new(),
            ext: TableRichMetadata::default(),
        }
    }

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

    /// Resolves full visual properties for cell `(row, col)` from native `6247`/`6003`/`f24..f27`/`DataStore.f7` and per-cell overrides.
    #[doc(hidden)]
    pub fn resolved_cell_visual(&self, row: u32, col: u32) -> ResolvedTableCellVisual {
        let cell = self.get_cell(row, col);
        let is_header_row = row < self.header_rows;
        let is_footer_row =
            self.ext.footer_rows > 0 && row >= self.rows.saturating_sub(self.ext.footer_rows);
        let is_header_col = col < self.ext.header_cols;
        let net = self.ext.style_network.as_deref();

        let region_text = if is_header_row {
            net.and_then(|n| n.header_row_text.as_ref())
        } else if is_footer_row {
            net.and_then(|n| n.footer_row_text.as_ref())
        } else if is_header_col {
            net.and_then(|n| n.header_col_text.as_ref())
        } else {
            net.and_then(|n| n.body_text.as_ref())
        };
        let region_cell = if is_header_row {
            net.and_then(|n| n.header_row_cell.as_ref())
        } else if is_footer_row {
            net.and_then(|n| n.footer_row_cell.as_ref())
        } else if is_header_col {
            net.and_then(|n| n.header_col_cell.as_ref())
        } else {
            net.and_then(|n| n.body_cell.as_ref())
        };
        let cell_text = self.ext.cell_text_styles.get(&(row, col));
        let rich = self.ext.rich_styles.get(&(row, col)).copied();

        let mut font_family = region_text
            .and_then(|t| t.font_family.clone())
            .unwrap_or_else(|| {
                if self.ext.legacy_style {
                    "Helvetica".to_string()
                } else {
                    "HelveticaNeue".to_string()
                }
            });
        let mut font_size_pt = region_text
            .and_then(|t| t.font_size_pt)
            .unwrap_or(if self.ext.legacy_style { 12.0 } else { 10.0 })
            .clamp(6.0, 96.0);
        let mut bold = cell.bold
            || region_text
                .and_then(|t| t.bold)
                .unwrap_or(is_header_row || is_footer_row);
        let mut italic = rich.map(|r| r.italic).unwrap_or(false)
            || region_text.and_then(|t| t.italic).unwrap_or(false);
        let mut fg_rgba = rich
            .and_then(|r| r.fg_rgba)
            .or_else(|| region_text.and_then(|t| t.fg_rgba));
        let mut align = cell.align;
        let mut explicit_left = region_text.map(|t| t.explicit_left).unwrap_or(false);
        if align == CellAlign::Auto {
            if let Some(ra) = region_text.and_then(|t| t.align) {
                align = ra;
            }
        }
        if let Some(ct) = cell_text {
            if let Some(ref f) = ct.font_family {
                font_family = f.clone();
            }
            if let Some(sz) = ct.font_size_pt {
                font_size_pt = sz.clamp(6.0, 96.0);
            }
            if let Some(b) = ct.bold {
                bold = b;
            }
            if let Some(it) = ct.italic {
                italic = it;
            }
            if let Some(fg) = ct.fg_rgba {
                fg_rgba = Some(fg);
            }
            if ct.explicit_left {
                align = CellAlign::Auto;
                explicit_left = true;
            } else if let Some(ca) = ct.align {
                align = ca;
                explicit_left = false;
            }
        }

        let cell_explicit_bg = rich.and_then(|r| r.bg_rgba);
        let mut bg_rgba = cell_explicit_bg.or_else(|| region_cell.and_then(|c| c.fill_rgba));
        if cell_explicit_bg.is_none()
            && bg_rgba.is_none_or(|c| (c & 0xFF) == 0)
            && !is_header_row
            && !is_footer_row
            && !is_header_col
        {
            if let Some(ts) = net.and_then(|n| n.table_style.as_ref()) {
                let alt_on = ts.alternating_rows_enabled.unwrap_or(false);
                if alt_on && (row.saturating_sub(self.header_rows) % 2 == 1) {
                    bg_rgba = ts.alternating_row_fill_rgba;
                }
            }
        }

        let vert_align = rich
            .map(|r| r.vert_align)
            .or_else(|| region_cell.and_then(|c| c.vert_align))
            .unwrap_or(BncVertAlign::Middle);

        let mut borders = self
            .ext
            .borders
            .get(&(row, col))
            .copied()
            .unwrap_or_default();
        if let Some(rc) = region_cell {
            merge_border_box_missing(&mut borders, &rc.borders);
        }
        if let Some(ts) = net.and_then(|n| n.table_style.as_ref()) {
            let footer_start = self.rows.saturating_sub(self.ext.footer_rows);
            let outer_border_on = ts.table_border_visible.unwrap_or(true);
            let header_outer_on = ts.table_header_border_visible.unwrap_or(outer_border_on);
            let h_on = ts.h_strokes_visible.unwrap_or(true);
            let v_on = ts.v_strokes_visible.unwrap_or(true);
            let hr_sep_on = ts.hr_separator_visible.unwrap_or(true);
            let hc_sep_on = ts.hc_separator_visible.unwrap_or(true);
            let footer_sep_on = ts.footer_separator_visible.unwrap_or(true);
            let hr_div_on = ts.hr_divider_visible.unwrap_or(h_on);
            let hc_div_on = ts.hc_divider_visible.unwrap_or(v_on);
            let footer_div_on = ts.footer_divider_visible.unwrap_or(h_on);

            let region_h = if is_header_row {
                ts.header_row_h_stroke.or(ts.body_h_stroke)
            } else if is_footer_row {
                ts.footer_row_h_stroke.or(ts.body_h_stroke)
            } else if is_header_col {
                ts.header_col_h_stroke.or(ts.body_h_stroke)
            } else {
                ts.body_h_stroke
            };
            let region_v = if is_header_row {
                ts.header_row_v_stroke.or(ts.body_v_stroke)
            } else if is_footer_row {
                ts.footer_row_v_stroke.or(ts.body_v_stroke)
            } else if is_header_col {
                ts.header_col_v_stroke.or(ts.body_v_stroke)
            } else {
                ts.body_v_stroke
            };

            let gate = |vis: bool, st: Option<BorderStroke>| -> Option<BorderStroke> {
                if vis {
                    st
                } else {
                    Some(BorderStroke::none())
                }
            };

            let top = if row == 0 {
                let border_st = if is_header_row {
                    ts.header_row_border_stroke
                        .or(ts.body_h_border_stroke)
                        .or(region_h)
                } else {
                    ts.body_h_border_stroke.or(region_h)
                };
                gate(
                    if is_header_row {
                        header_outer_on
                    } else {
                        outer_border_on
                    },
                    border_st,
                )
            } else if self.header_rows > 0 && row == self.header_rows {
                gate(hr_sep_on, ts.header_row_separator_stroke.or(region_h))
            } else if self.ext.footer_rows > 0 && row == footer_start {
                gate(footer_sep_on, ts.footer_row_separator_stroke.or(region_h))
            } else {
                let vis = if is_header_row {
                    hr_div_on
                } else if is_footer_row {
                    footer_div_on
                } else {
                    h_on
                };
                gate(vis, region_h)
            };

            let bottom = if row + 1 >= self.rows {
                let border_st = if is_footer_row {
                    ts.footer_row_border_stroke
                        .or(ts.body_h_border_stroke)
                        .or(region_h)
                } else if is_header_row {
                    ts.header_row_border_stroke
                        .or(ts.body_h_border_stroke)
                        .or(region_h)
                } else {
                    ts.body_h_border_stroke.or(region_h)
                };
                gate(outer_border_on, border_st)
            } else if is_header_row && row + 1 == self.header_rows {
                gate(hr_sep_on, ts.header_row_separator_stroke.or(region_h))
            } else if self.ext.footer_rows > 0 && row + 1 == footer_start {
                gate(footer_sep_on, ts.footer_row_separator_stroke.or(region_h))
            } else {
                let vis = if is_header_row {
                    hr_div_on
                } else if is_footer_row {
                    footer_div_on
                } else {
                    h_on
                };
                gate(vis, region_h)
            };

            let left = if col == 0 {
                let border_st = if is_header_col {
                    ts.header_col_border_stroke
                        .or(ts.body_v_border_stroke)
                        .or(region_v)
                } else if is_header_row {
                    ts.header_row_border_stroke
                        .or(ts.body_v_border_stroke)
                        .or(region_v)
                } else {
                    ts.body_v_border_stroke.or(region_v)
                };
                gate(
                    if is_header_col || is_header_row {
                        header_outer_on
                    } else {
                        outer_border_on
                    },
                    border_st,
                )
            } else if !is_header_row && self.ext.header_cols > 0 && col == self.ext.header_cols {
                gate(hc_sep_on, ts.header_col_separator_stroke.or(region_v))
            } else {
                let vis = if is_header_col { hc_div_on } else { v_on };
                gate(vis, region_v)
            };

            let right = if col + 1 >= self.cols {
                let border_st = if is_header_row {
                    ts.header_row_border_stroke
                        .or(ts.body_v_border_stroke)
                        .or(region_v)
                } else if is_footer_row {
                    ts.footer_row_border_stroke
                        .or(ts.body_v_border_stroke)
                        .or(region_v)
                } else {
                    ts.body_v_border_stroke.or(region_v)
                };
                gate(outer_border_on, border_st)
            } else if !is_header_row && is_header_col && col + 1 == self.ext.header_cols {
                gate(hc_sep_on, ts.header_col_separator_stroke.or(region_v))
            } else {
                let vis = if is_header_col { hc_div_on } else { v_on };
                gate(vis, region_v)
            };

            let ts_box = CellBorderBox::from_edges(top, right, bottom, left);
            merge_border_box_missing(&mut borders, &ts_box);
        }

        let region_padding = if is_header_row {
            net.and_then(|n| n.header_row_cell_padding)
        } else if is_footer_row {
            net.and_then(|n| n.footer_row_cell_padding)
        } else if is_header_col {
            net.and_then(|n| n.header_col_cell_padding)
        } else {
            net.and_then(|n| n.body_cell_padding)
        }
        .or_else(|| net.and_then(|n| n.body_cell_padding))
        .unwrap_or(if self.ext.legacy_style {
            [5.0, 4.0, 5.0, 4.0]
        } else {
            [4.0, 4.0, 4.0, 4.0]
        });
        let padding_pt = net
            .and_then(|n| n.cell_paddings.get(&(row, col)).copied())
            .unwrap_or(region_padding);

        let region_wrap = if is_header_row {
            net.and_then(|n| n.header_row_cell_text_wrap)
        } else if is_footer_row {
            net.and_then(|n| n.footer_row_cell_text_wrap)
        } else if is_header_col {
            net.and_then(|n| n.header_col_cell_text_wrap)
        } else {
            net.and_then(|n| n.body_cell_text_wrap)
        };
        let text_wrap = net
            .and_then(|n| n.cell_text_wraps.get(&(row, col)).copied())
            .or(region_wrap)
            .unwrap_or(true);

        let region_fill_spec = if is_header_row {
            net.and_then(|n| n.header_row_cell_fill_spec.as_ref())
        } else if is_footer_row {
            net.and_then(|n| n.footer_row_cell_fill_spec.as_ref())
        } else if is_header_col {
            net.and_then(|n| n.header_col_cell_fill_spec.as_ref())
        } else {
            net.and_then(|n| n.body_cell_fill_spec.as_ref())
        };
        let fill_spec = net
            .and_then(|n| n.cell_fill_specs.get(&(row, col)).cloned())
            .or_else(|| region_fill_spec.cloned())
            .or_else(|| bg_rgba.map(CellFillSpec::Solid));
        if bg_rgba.is_none() {
            bg_rgba = fill_spec.as_ref().and_then(|fs| fs.representative_rgba());
        }

        let cell_control = self.ext.cell_controls.get(&(row, col)).cloned();
        let formula_error_message = self
            .ext
            .formula_error_cells
            .get(&(row, col))
            .cloned()
            .or_else(|| match self.ext.typed_values.get(&(row, col)) {
                Some(CalcValue::Error(e)) => Some(e.code_str().to_string()),
                _ => None,
            });
        let has_formula_error_badge = formula_error_message.is_some();

        ResolvedTableCellVisual {
            bg_rgba,
            fg_rgba,
            font_family,
            font_size_pt,
            bold,
            italic,
            align,
            explicit_left,
            vert_align,
            borders,
            row_span: cell.row_span.max(1),
            col_span: cell.col_span.max(1),
            padding_pt,
            text_wrap,
            fill_spec,
            cell_control,
            has_formula_error_badge,
            formula_error_message,
            is_header_row,
            is_header_col,
            is_footer_row,
            legacy_style: self.ext.legacy_style,
            rich_paragraphs: net
                .and_then(|n| n.rich_paragraphs.get(&(row, col)))
                .cloned()
                .unwrap_or_default(),
            cell_image: net.and_then(|n| n.cell_images.get(&(row, col))).cloned(),
        }
    }

    /// Returns `true` when this table was decoded from an unmodified native archive.
    #[doc(hidden)]
    pub fn is_native_archive(&self) -> bool {
        self.ext.is_native_archive
    }

    /// Returns `true` when any formula cell lacks a non-empty cached value.
    #[doc(hidden)]
    pub fn has_uncached_formulas(&self) -> bool {
        self.ext.formulas.keys().any(|coord| {
            let has_typed = self
                .ext
                .typed_values
                .get(coord)
                .is_some_and(|v| !matches!(v, CalcValue::Empty));
            let has_cell = self
                .cells
                .get(coord)
                .is_some_and(|c| !matches!(c.value, CellValue::Empty));
            !has_typed && !has_cell
        })
    }

    /// Returns the decoded `DataStore.f21` control widget spec for `(row, col)` when present.
    #[doc(hidden)]
    pub fn cell_control(&self, row: u32, col: u32) -> Option<&NativeCellControlSpec> {
        self.ext.cell_controls.get(&(row, col))
    }

    /// Evaluates conditional highlight rules for cell `(row, col)` under `SecurityBudget` bounds.
    #[doc(hidden)]
    pub fn evaluate_cell_conditional_style(
        &self,
        row: u32,
        col: u32,
        col_summary: Option<&ColumnNumericSummary>,
        budget: &SecurityBudget,
    ) -> Result<Option<ConditionalStylePatch>, BudgetViolation> {
        budget.validate()?;
        let Some(rules) = self.ext.cond_rules.get(&(row, col)) else {
            return Ok(None);
        };
        let cv = self
            .ext
            .typed_values
            .get(&(row, col))
            .cloned()
            .unwrap_or_else(|| self.get_cell(row, col).value.to_calc_value());
        rules.evaluate_bounded(&cv, col_summary, budget)
    }

    /// Formats cell `(row, col)` with native number/currency/accounting/error formatting and
    /// applies bounded conditional style overrides (fill, text color, bold, italic).
    #[doc(hidden)]
    pub fn format_and_evaluate_cell(
        &self,
        row: u32,
        col: u32,
        col_summary: Option<&ColumnNumericSummary>,
        budget: &SecurityBudget,
    ) -> Result<FormattedCellDisplay, BudgetViolation> {
        budget.validate()?;
        let tc = self.get_cell(row, col);
        let cv = self
            .ext
            .typed_values
            .get(&(row, col))
            .cloned()
            .unwrap_or_else(|| tc.value.to_calc_value());
        let mut disp = if let Some(native_fmt) = self.ext.native_formats.get(&(row, col)) {
            native_fmt.format_value(&cv)
        } else if let Some(fmt) = self.ext.formats.get(&(row, col)) {
            fmt.format_value(&cv)
        } else {
            CellDataFormat::Automatic.format_value(&cv)
        };
        if let Some(ctrl) = self.ext.cell_controls.get(&(row, col)) {
            if matches!(ctrl.kind, CellControlKind::PopUpMenu(_)) {
                if let Some(label) = ctrl.popup_display_text(&cv) {
                    disp.text = label;
                }
            }
        }
        if let Some(err_msg) = self.ext.formula_error_cells.get(&(row, col)) {
            disp.is_formula_error = true;
            if disp.text.is_empty() {
                disp.text = err_msg.clone();
            }
            disp.override_fg_rgba = Some(COLOR_NEGATIVE_RED_RGBA);
            disp.error_badge_rgba = Some(COLOR_FORMULA_ERROR_BADGE_RGBA);
            disp.error_badge_glyph = Some('!');
        }
        if let Some(rules) = self.ext.cond_rules.get(&(row, col)) {
            rules.apply_to_display_bounded(&cv, col_summary, &mut disp, budget)?;
        }
        Ok(disp)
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
            for (&(r, c), ts) in &table.ext.cell_text_styles {
                if ts.explicit_left {
                    if let Some(entry) = sh.cells.get_mut(&CellCoord::new(r, c)) {
                        entry.horiz_align = BncHorizAlign::Left;
                    }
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

    let col_bucket_obj = encode_header_bucket_6006(
        &col_bucket_id,
        &packed.col_widths_pt,
        &table.ext.hidden_cols,
        table.rows,
    );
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
    if table.ext.freeze_header_cols {
        model_msg.set_bool(13, true);
    }
    model_msg.set_f64(16, table.default_row_height_pt as f64);
    model_msg.set_f64(17, avg_col_w);
    model_msg.set_bytes(18, encode_reference(cell_style_id));
    if table.ext.title_enabled {
        model_msg.set_bool(22, true);
    }
    model_msg.set_bool(29, table.repeat_header_rows);
    if table.ext.title_border_enabled {
        model_msg.set_bool(30, true);
    }
    if table.ext.title_height_pt.is_finite() && table.ext.title_height_pt > 0.0 {
        model_msg.set_f64(33, table.ext.title_height_pt as f64);
    }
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
    raw_native_formulas: &BTreeMap<u32, Vec<u8>>,
    uid_map: Option<&TableUidMap>,
    header_names: Option<&HeaderNameLookup>,
    native_budget: &SecurityBudget,
    format_map: &BTreeMap<u32, String>,
    native_format_map: &BTreeMap<u32, CellDataFormat>,
    native_format_spec_map: &BTreeMap<u32, NativeFormatSpec>,
    cond_map: &BTreeMap<u32, String>,
    native_cond_map: &BTreeMap<u32, ConditionalFormatRuleSet>,
    control_map: &BTreeMap<u32, NativeCellControlSpec>,
    border_map: &BTreeMap<u32, String>,
    cell_style_map: &BTreeMap<u32, CellStyleProperties>,
    cell_style_extra_map: &BTreeMap<u32, CellStyleExtra>,
    text_style_map_f7: &BTreeMap<u32, TableTextStyleSpec>,
    out_cells: &mut BTreeMap<(u32, u32), TableCell>,
    out_ext: &mut TableRichMetadata,
    explicit_va_cells: &mut std::collections::BTreeSet<(u32, u32)>,
) {
    if !matches!(rec.value, CalcValue::Empty) {
        out_ext
            .typed_values
            .insert((row_idx, col_u32), rec.value.clone());
    }
    if let CalcValue::Error(err) = rec.value {
        out_ext
            .formula_error_cells
            .insert((row_idx, col_u32), err.code_str().to_string());
    } else if rec.formula_error_key.is_some() {
        out_ext
            .formula_error_cells
            .entry((row_idx, col_u32))
            .or_insert_with(|| "#VALUE!".to_string());
    }
    if let Some(fk) = rec.formula_key {
        let mut resolved_formula = None;
        if let Some(raw_blob) = raw_native_formulas.get(&fk) {
            let mut fctx = FormulaDecompileContext::at(row_idx, col_u32);
            fctx.uid_map = uid_map;
            fctx.header_names = header_names;
            if let Ok(decompiled) =
                decompile_tsce_native_formula_archive(raw_blob, &fctx, native_budget)
            {
                resolved_formula = Some(decompiled);
            }
        }
        if resolved_formula.is_none() {
            resolved_formula = formula_map.get(&fk).filter(|s| !s.is_empty()).cloned();
        }
        if let Some(f_str) = resolved_formula {
            out_ext.formulas.insert((row_idx, col_u32), f_str);
        }
    }
    if let Some(fmk) = rec.format_key {
        if let Some(spec) = format_map.get(&fmk).filter(|s| !s.is_empty()) {
            out_ext
                .formats
                .insert((row_idx, col_u32), CellDataFormat::decode_spec_string(spec));
        } else if let Some(native_fmt) = native_format_map.get(&fmk) {
            out_ext
                .formats
                .insert((row_idx, col_u32), native_fmt.clone());
        }
        if let Some(native_spec) = native_format_spec_map.get(&fmk) {
            out_ext
                .native_formats
                .insert((row_idx, col_u32), native_spec.clone());
        }
    }
    if let Some(ck) = rec.cond_rule_key {
        if let Some(spec) = cond_map.get(&ck).filter(|s| !s.is_empty()) {
            out_ext.cond_rules.insert(
                (row_idx, col_u32),
                ConditionalFormatRuleSet::decode_spec_string(spec),
            );
        } else if let Some(native_rules) = native_cond_map.get(&ck) {
            out_ext
                .cond_rules
                .insert((row_idx, col_u32), native_rules.clone());
        }
    }
    if let Some(ctrl_k) = rec.control_key {
        if let Some(ctrl) = control_map.get(&ctrl_k) {
            out_ext
                .cell_controls
                .insert((row_idx, col_u32), ctrl.clone());
        }
    }
    let style_props = rec.style_key.and_then(|sk| cell_style_map.get(&sk));
    let style_extra = rec.style_key.and_then(|sk| cell_style_extra_map.get(&sk));
    if let Some(ex) = style_extra {
        if let Some(ref mut net) = out_ext.style_network {
            if let Some(wrap) = ex.text_wrap {
                net.cell_text_wraps.insert((row_idx, col_u32), wrap);
            }
            if let Some(pad) = ex.padding_pt {
                net.cell_paddings.insert((row_idx, col_u32), pad);
            }
            if let Some(ref fs) = ex.fill_spec {
                net.cell_fill_specs.insert((row_idx, col_u32), fs.clone());
            }
        }
    }
    let cell_text_spec = rec
        .text_style_key
        .and_then(|tk| text_style_map_f7.get(&tk))
        .or_else(|| rec.style_key.and_then(|sk| text_style_map_f7.get(&sk)));
    if let Some(ts) = cell_text_spec {
        out_ext
            .cell_text_styles
            .insert((row_idx, col_u32), ts.clone());
    }
    if rec.horiz_align == BncHorizAlign::Left {
        let ts = out_ext
            .cell_text_styles
            .entry((row_idx, col_u32))
            .or_default();
        ts.explicit_left = true;
    }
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
        .or_else(|| style_props.and_then(|s| s.fill_rgba))
        .or_else(|| {
            style_extra
                .and_then(|e| e.fill_spec.as_ref())
                .and_then(|fs| fs.representative_rgba())
        });
    let style_va = style_props.and_then(|s| s.vert_align);
    let has_explicit_va = rec.vert_align != BncVertAlign::Middle || style_va.is_some();
    let vert_align = if rec.vert_align != BncVertAlign::Middle {
        rec.vert_align
    } else {
        style_va.unwrap_or(rec.vert_align)
    };
    if has_explicit_va {
        explicit_va_cells.insert((row_idx, col_u32));
    }
    if rec.italic || bg_rgba.is_some() || rec.fg_rgba.is_some() || has_explicit_va {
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
    rich_entries: &BTreeMap<u32, DecodedRichCellEntry>,
    formula_map: &BTreeMap<u32, String>,
    raw_native_formulas: &BTreeMap<u32, Vec<u8>>,
    uid_map: Option<&TableUidMap>,
    header_names: Option<&HeaderNameLookup>,
    native_budget: &SecurityBudget,
    format_map: &BTreeMap<u32, String>,
    native_format_map: &BTreeMap<u32, CellDataFormat>,
    native_format_spec_map: &BTreeMap<u32, NativeFormatSpec>,
    cond_map: &BTreeMap<u32, String>,
    native_cond_map: &BTreeMap<u32, ConditionalFormatRuleSet>,
    control_map: &BTreeMap<u32, NativeCellControlSpec>,
    border_map: &BTreeMap<u32, String>,
    cell_style_map: &BTreeMap<u32, CellStyleProperties>,
    cell_style_extra_map: &BTreeMap<u32, CellStyleExtra>,
    text_style_map_f7: &BTreeMap<u32, TableTextStyleSpec>,
    out_cells: &mut BTreeMap<(u32, u32), TableCell>,
    out_ext: &mut TableRichMetadata,
    explicit_va_cells: &mut std::collections::BTreeSet<(u32, u32)>,
) -> Result<(), WireError> {
    let row_msg = RawMessage::decode(row_bytes)?;
    let row_idx = row_base_offset + (row_msg.get_varint(1).unwrap_or(0) as u32);
    let has_wide_offsets = row_msg.get_bool(8).unwrap_or(false);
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
        if let Some(byte_pos) = resolve_tile_row_byte_offset(off, has_wide_offsets, buf.len())? {
            active_offsets.push((col, byte_pos));
        }
    }
    let mut sorted_bounds: Vec<usize> = active_offsets.iter().map(|&(_, o)| o).collect();
    sorted_bounds.push(buf.len());
    sorted_bounds.sort_unstable();
    sorted_bounds.dedup();

    for &(col, pos) in &active_offsets {
        if pos.checked_add(2).is_none_or(|e| e > buf.len()) {
            return Err(WireError::UnexpectedEof);
        }
        let col_u32 = col as u32;
        if !prefer_v1 && buf[pos] == 5 && pos.checked_add(12).is_some_and(|e| e <= buf.len()) {
            if let Some(cur) = BncV5Cursor::open(buf, pos) {
                let rec = cur.decode_record(row_idx < header_rows, strings, rich_texts);
                if let Some(rk) = cur.rich_text_key() {
                    if let Some(entry) = rich_entries.get(&rk) {
                        if let Some(ref mut net) = out_ext.style_network {
                            if !entry.paragraphs.is_empty()
                                && net.rich_paragraphs.len() < MAX_RICH_CELL_TABLE_ENTRIES
                            {
                                net.rich_paragraphs
                                    .insert((row_idx, col_u32), entry.paragraphs.clone());
                            }
                            if let Some(ref img) = entry.cell_image {
                                if net.cell_images.len() < MAX_CELL_IMAGE_ENTRIES {
                                    net.cell_images.insert((row_idx, col_u32), img.clone());
                                }
                            }
                        }
                    }
                }
                apply_decoded_bnc_record(
                    row_idx,
                    col_u32,
                    &rec,
                    formula_map,
                    raw_native_formulas,
                    uid_map,
                    header_names,
                    native_budget,
                    format_map,
                    native_format_map,
                    native_format_spec_map,
                    cond_map,
                    native_cond_map,
                    control_map,
                    border_map,
                    cell_style_map,
                    cell_style_extra_map,
                    text_style_map_f7,
                    out_cells,
                    out_ext,
                    explicit_va_cells,
                );
                continue;
            }
        }

        let cell_end = sorted_bounds
            .iter()
            .copied()
            .find(|&b| b > pos)
            .unwrap_or(buf.len());
        if (1..=4).contains(&buf[pos]) && pos.checked_add(12).is_some_and(|e| e <= cell_end) {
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
                    raw_native_formulas,
                    uid_map,
                    header_names,
                    native_budget,
                    format_map,
                    native_format_map,
                    native_format_spec_map,
                    cond_map,
                    native_cond_map,
                    control_map,
                    border_map,
                    cell_style_map,
                    cell_style_extra_map,
                    text_style_map_f7,
                    out_cells,
                    out_ext,
                    explicit_va_cells,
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

struct DecodedRichCellEntry {
    plain_text: String,
    paragraphs: Vec<TableCellRichParagraph>,
    cell_image: Option<TableCellInlineImage>,
}

const MAX_RICH_CELL_PARAGRAPHS: usize = 64;
const MAX_RICH_CELL_RUNS: usize = 128;
const MAX_CELL_MASK_VERBS: usize = 1024;

#[derive(Default, Clone)]
struct RichCellCharProps {
    font_family: Option<String>,
    font_size_pt: Option<f32>,
    bold: Option<bool>,
    italic: Option<bool>,
    fg_rgba: Option<u32>,
    capitalization: Option<crate::TextCapitalization>,
    tracking_em: Option<f32>,
}

impl RichCellCharProps {
    fn merge_override(&mut self, child: &Self) {
        if child.font_family.is_some() {
            self.font_family = child.font_family.clone();
        }
        if child.font_size_pt.is_some() {
            self.font_size_pt = child.font_size_pt;
        }
        if child.bold.is_some() {
            self.bold = child.bold;
        }
        if child.italic.is_some() {
            self.italic = child.italic;
        }
        if child.fg_rgba.is_some() {
            self.fg_rgba = child.fg_rgba;
        }
        if child.capitalization.is_some() {
            self.capitalization = child.capitalization;
        }
        if child.tracking_em.is_some() {
            self.tracking_em = child.tracking_em;
        }
    }
}

#[derive(Default, Clone)]
struct RichCellParaProps {
    char_props: RichCellCharProps,
    space_before_pt: Option<f32>,
    space_after_pt: Option<f32>,
    line_spacing_mult: Option<f32>,
    align: Option<CellAlign>,
}

fn decode_char_props_from_f11(cm: &RawMessage) -> RichCellCharProps {
    let mut props = RichCellCharProps::default();
    if let Some(sz) = cm.get_f32(3) {
        if sz.is_finite() && sz > 1.0 && sz < 200.0 {
            props.font_size_pt = Some(sz);
        }
    }
    if let Ok(Some(fname)) = cm.get_str(5) {
        if !fname.is_empty() {
            props.font_family = Some(fname.to_string());
            if fname.contains("Bold") {
                props.bold = Some(true);
            }
            if fname.contains("Italic") || fname.contains("Oblique") {
                props.italic = Some(true);
            }
        }
    }
    if let Some(b) = cm.get_bool(1) {
        props.bold = Some(b);
    }
    if let Some(it) = cm.get_bool(2) {
        props.italic = Some(it);
    }
    if let Some(col_b) = cm.get_bytes(7) {
        if !col_b.is_empty() {
            if let Ok(c) = crate::RgbaColor::from_tsp_color_bytes(col_b) {
                props.fg_rgba = Some(pack_rgba_u32(c));
            }
        }
    }
    if let Some(cap) = cm.get_varint(13).or_else(|| cm.get_varint(23)) {
        props.capitalization = Some(crate::TextCapitalization::from_u64(cap));
    }
    if let Some(tr) = cm.get_f32(27) {
        if tr.is_finite() && tr.abs() <= 2.0 {
            props.tracking_em = Some(tr);
        }
    }
    props
}

fn resolve_rich_cell_char_style(
    style_id: ObjectId,
    all_objs: &BTreeMap<ObjectId, &ArchiveObject>,
) -> Option<RichCellCharProps> {
    let obj = all_objs.get(&style_id)?;
    if !matches!(
        obj.primary_type(),
        Some(crate::MSG_CHAR_STYLE | crate::MSG_PARA_STYLE)
    ) {
        return None;
    }
    let mut chain: Vec<RichCellCharProps> = Vec::new();
    let mut visited: Vec<ObjectId> = Vec::new();
    let mut cur = style_id;
    for _ in 0..MAX_CELL_STYLE_INHERITANCE_DEPTH {
        if visited.contains(&cur) {
            break;
        }
        visited.push(cur);
        let Some(o) = all_objs.get(&cur) else {
            break;
        };
        if !matches!(
            o.primary_type(),
            Some(crate::MSG_CHAR_STYLE | crate::MSG_PARA_STYLE)
        ) {
            break;
        }
        let Some(msg) = o.primary_message() else {
            break;
        };
        let layer = msg
            .get_bytes(11)
            .and_then(|cb| RawMessage::decode(cb).ok())
            .map(|cm| decode_char_props_from_f11(&cm))
            .unwrap_or_default();
        chain.push(layer);
        let next_parent = msg
            .get_bytes(1)
            .and_then(|b| RawMessage::decode(b).ok())
            .and_then(|sup| sup.get_bytes(3).map(|x| x.to_vec()))
            .and_then(|pb| decode_reference(&pb).ok());
        match next_parent {
            Some(pid) => cur = pid,
            None => break,
        }
    }
    let mut out = RichCellCharProps::default();
    for layer in chain.iter().rev() {
        out.merge_override(layer);
    }
    Some(out)
}

fn resolve_rich_cell_para_style(
    style_id: ObjectId,
    all_objs: &BTreeMap<ObjectId, &ArchiveObject>,
) -> Option<RichCellParaProps> {
    let mut chain: Vec<RichCellParaProps> = Vec::new();
    let mut visited: Vec<ObjectId> = Vec::new();
    let mut cur = style_id;
    for _ in 0..MAX_CELL_STYLE_INHERITANCE_DEPTH {
        if visited.contains(&cur) {
            break;
        }
        visited.push(cur);
        let Some(o) = all_objs.get(&cur) else {
            break;
        };
        if o.primary_type() != Some(crate::MSG_PARA_STYLE) {
            break;
        }
        let Some(msg) = o.primary_message() else {
            break;
        };
        let mut layer = RichCellParaProps::default();
        if let Some(cb) = msg.get_bytes(11) {
            if let Ok(cm) = RawMessage::decode(cb) {
                layer.char_props = decode_char_props_from_f11(&cm);
            }
        }
        if let Some(pb) = msg.get_bytes(12) {
            if let Ok(pm) = RawMessage::decode(pb) {
                if let Some(a) = pm.get_varint(1) {
                    layer.align = Some(match a {
                        1 => CellAlign::Right,
                        2 => CellAlign::Center,
                        _ => CellAlign::Auto,
                    });
                }
                if let Some(ls_b) = pm.get_bytes(13) {
                    if let Ok(ls_m) = RawMessage::decode(ls_b) {
                        if let Some(mult) = ls_m.get_f32(2) {
                            if mult.is_finite() && mult > 0.2 && mult < 5.0 {
                                layer.line_spacing_mult = Some(mult);
                            }
                        }
                    }
                }
                if let Some(sa) = pm.get_f32(20) {
                    if sa.is_finite() && (0.0..=144.0).contains(&sa) {
                        layer.space_after_pt = Some(sa);
                    }
                }
                if let Some(sb) = pm.get_f32(21) {
                    if sb.is_finite() && (0.0..=144.0).contains(&sb) {
                        layer.space_before_pt = Some(sb);
                    }
                }
            }
        }
        chain.push(layer);
        let next_parent = msg
            .get_bytes(1)
            .and_then(|b| RawMessage::decode(b).ok())
            .and_then(|sup| sup.get_bytes(3).map(|x| x.to_vec()))
            .and_then(|pb| decode_reference(&pb).ok());
        match next_parent {
            Some(pid) => cur = pid,
            None => break,
        }
    }
    if chain.is_empty() {
        return None;
    }
    let mut out = RichCellParaProps::default();
    for layer in chain.iter().rev() {
        out.char_props.merge_override(&layer.char_props);
        if layer.space_before_pt.is_some() {
            out.space_before_pt = layer.space_before_pt;
        }
        if layer.space_after_pt.is_some() {
            out.space_after_pt = layer.space_after_pt;
        }
        if layer.line_spacing_mult.is_some() {
            out.line_spacing_mult = layer.line_spacing_mult;
        }
        if layer.align.is_some() {
            out.align = layer.align;
        }
    }
    Some(out)
}

fn decode_storage_style_table(st_msg: &RawMessage, field_no: u32) -> Vec<(u32, Option<ObjectId>)> {
    let mut out = Vec::new();
    let Some(tbl_b) = st_msg.get_bytes(field_no) else {
        return out;
    };
    let Ok(tbl_m) = RawMessage::decode(tbl_b) else {
        return out;
    };
    for ent_b in tbl_m.get_all_bytes(1).into_iter().take(512) {
        if let Ok(ent_m) = RawMessage::decode(ent_b) {
            let idx = ent_m.get_varint(1).unwrap_or(0) as u32;
            let oid = ent_m.get_bytes(2).and_then(|b| decode_reference(b).ok());
            out.push((idx, oid));
        }
    }
    out.sort_by_key(|&(i, _)| i);
    out
}

fn decode_rich_cell_inline_image(
    st_msg: &RawMessage,
    all_objs: &BTreeMap<ObjectId, &ArchiveObject>,
) -> Option<TableCellInlineImage> {
    let att_runs = decode_storage_style_table(st_msg, 9);
    for (_, oid_opt) in att_runs {
        let Some(att_id) = oid_opt else {
            continue;
        };
        let Some(att_obj) = all_objs.get(&att_id) else {
            continue;
        };
        if att_obj.primary_type() != Some(crate::MSG_DRAWABLE_ATTACHMENT) {
            continue;
        }
        let Some(drawable_id) = att_obj
            .primary_message()
            .and_then(|m| m.get_bytes(1))
            .and_then(|b| decode_reference(b).ok())
        else {
            continue;
        };
        let Some(img_obj) = all_objs.get(&drawable_id) else {
            continue;
        };
        if img_obj.primary_type() != Some(crate::MSG_IMAGE) {
            continue;
        }
        let Some(img_msg) = img_obj.primary_message() else {
            continue;
        };
        let (mut w_pt, mut h_pt) = (64.0f32, 64.0f32);
        if let Some(sb) = img_msg.get_bytes(4) {
            if let Ok(sm) = RawMessage::decode(sb) {
                let w = sm.get_f32(1).unwrap_or(0.0);
                let h = sm.get_f32(2).unwrap_or(0.0);
                if w.is_finite() && w > 1.0 && w < 2000.0 {
                    w_pt = w;
                }
                if h.is_finite() && h > 1.0 && h < 2000.0 {
                    h_pt = h;
                }
            }
        }
        let data_id = img_msg
            .get_bytes(11)
            .and_then(|b| RawMessage::decode(b).ok())
            .and_then(|dm| dm.get_varint(1))
            .unwrap_or(0);
        if data_id == 0 {
            continue;
        }
        let mut mask_verbs = Vec::new();
        if let Some(mask_id) = img_msg.get_bytes(5).and_then(|b| decode_reference(b).ok()) {
            let mut mini_objs = vec![(*img_obj).clone()];
            if let Some(mask_obj) = all_objs.get(&mask_id) {
                mini_objs.push((*mask_obj).clone());
            }
            if let Ok(layer) =
                pgx2_drawable::DrawableSceneLayer::decode_from_iwa_objects(&mini_objs)
            {
                if let Some(node) = layer.nodes.first() {
                    if let pgx2_drawable::DrawableContent::RasterMedia(ref media) = node.content {
                        if let Some(ref mask) = media.mask {
                            let c = mask.crop_norm_rect;
                            let mask_frame = pgx2_drawable::RectF32::from_xywh(
                                c.min_x * w_pt,
                                c.min_y * h_pt,
                                (c.width() * w_pt).max(1.0),
                                (c.height() * h_pt).max(1.0),
                            );
                            let (bp, _) = mask.mask_shape.resolve_local_path(mask_frame);
                            for verb in bp.verbs.iter().take(MAX_CELL_MASK_VERBS) {
                                match *verb {
                                    pgx2_drawable::PathVerb::MoveTo(p) => {
                                        if p.x.is_finite() && p.y.is_finite() {
                                            mask_verbs.push(TableCellMaskVerb::MoveTo(p.x, p.y));
                                        }
                                    }
                                    pgx2_drawable::PathVerb::LineTo(p) => {
                                        if p.x.is_finite() && p.y.is_finite() {
                                            mask_verbs.push(TableCellMaskVerb::LineTo(p.x, p.y));
                                        }
                                    }
                                    pgx2_drawable::PathVerb::CubicTo {
                                        ctrl1: c1,
                                        ctrl2: c2,
                                        to: p,
                                    } => {
                                        if c1.x.is_finite()
                                            && c1.y.is_finite()
                                            && c2.x.is_finite()
                                            && c2.y.is_finite()
                                            && p.x.is_finite()
                                            && p.y.is_finite()
                                        {
                                            mask_verbs.push(TableCellMaskVerb::CubicTo(
                                                c1.x, c1.y, c2.x, c2.y, p.x, p.y,
                                            ));
                                        }
                                    }
                                    pgx2_drawable::PathVerb::Close => {
                                        mask_verbs.push(TableCellMaskVerb::Close);
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                }
            }
        }
        return Some(TableCellInlineImage {
            data_id,
            asset_name: format!("image-{}.png", data_id),
            width_pt: w_pt,
            height_pt: h_pt,
            mask_verbs,
        });
    }
    None
}

fn decode_rich_cell_paragraphs(
    text: &str,
    st_msg: &RawMessage,
    all_objs: &BTreeMap<ObjectId, &ArchiveObject>,
) -> Vec<TableCellRichParagraph> {
    if text.chars().all(|c| c == '\u{FFFC}' || c.is_whitespace()) {
        return Vec::new();
    }
    let para_runs = decode_storage_style_table(st_msg, 5);
    let char_runs = decode_storage_style_table(st_msg, 8);
    if para_runs.is_empty() && char_runs.is_empty() {
        return Vec::new();
    }
    let resolved_paras: Vec<(u32, RichCellParaProps)> = para_runs
        .iter()
        .filter_map(|&(idx, oid)| {
            oid.and_then(|id| resolve_rich_cell_para_style(id, all_objs))
                .map(|p| (idx, p))
        })
        .collect();
    let resolved_chars: Vec<(u32, Option<RichCellCharProps>)> = char_runs
        .iter()
        .map(|&(idx, oid)| {
            (
                idx,
                oid.and_then(|id| resolve_rich_cell_char_style(id, all_objs)),
            )
        })
        .collect();
    let has_distinct_styling = resolved_chars.iter().any(|(_, c)| c.is_some())
        || resolved_paras.len() > 1
        || resolved_paras
            .iter()
            .any(|(_, p)| p.space_after_pt.is_some() || p.space_before_pt.is_some());
    if !has_distinct_styling {
        return Vec::new();
    }

    let mut out = Vec::new();
    let mut u16_pos = 0u32;
    let mut total_runs = 0usize;
    for raw_para in text.split('\n').take(MAX_RICH_CELL_PARAGRAPHS) {
        let para_len = raw_para.encode_utf16().count() as u32;
        let para_end = u16_pos.saturating_add(para_len);
        let p_props = resolved_paras
            .iter()
            .rfind(|&&(idx, _)| idx <= u16_pos)
            .map(|(_, p)| p.clone())
            .unwrap_or_default();
        let mut cuts = vec![u16_pos, para_end];
        for &(ci, _) in &resolved_chars {
            if ci > u16_pos && ci < para_end {
                cuts.push(ci);
            }
        }
        cuts.sort_unstable();
        cuts.dedup();

        let mut runs = Vec::new();
        let mut cur_byte = 0usize;
        let mut cur_u16 = u16_pos;
        let mut chars_iter = raw_para.char_indices().peekable();
        for win in cuts.windows(2) {
            if total_runs >= MAX_RICH_CELL_RUNS {
                break;
            }
            let seg_s = win[0];
            let seg_e = win[1];
            if seg_e <= seg_s {
                continue;
            }
            while cur_u16 < seg_s {
                if let Some((_, ch)) = chars_iter.next() {
                    cur_u16 = cur_u16.saturating_add(ch.len_utf16() as u32);
                    cur_byte = chars_iter
                        .peek()
                        .map(|&(bi, _)| bi)
                        .unwrap_or(raw_para.len());
                } else {
                    break;
                }
            }
            let byte_start = cur_byte;
            while cur_u16 < seg_e {
                if let Some((_, ch)) = chars_iter.next() {
                    cur_u16 = cur_u16.saturating_add(ch.len_utf16() as u32);
                    cur_byte = chars_iter
                        .peek()
                        .map(|&(bi, _)| bi)
                        .unwrap_or(raw_para.len());
                } else {
                    break;
                }
            }
            let seg_txt: String = raw_para[byte_start..cur_byte]
                .chars()
                .filter(|&c| c != '\u{FFFC}' && c != '\r')
                .collect();
            if seg_txt.is_empty() {
                continue;
            }
            let mut eff = p_props.char_props.clone();
            if let Some(Some(cp)) = resolved_chars
                .iter()
                .rfind(|&&(idx, _)| idx <= seg_s)
                .map(|(_, c)| c)
            {
                eff.merge_override(cp);
            }
            runs.push(TableCellRichRun {
                text: seg_txt,
                font_family: eff.font_family,
                font_size_pt: eff.font_size_pt,
                bold: eff.bold,
                italic: eff.italic,
                fg_rgba: eff.fg_rgba,
                capitalization: eff
                    .capitalization
                    .unwrap_or(crate::TextCapitalization::None),
                tracking_em: eff.tracking_em,
            });
            total_runs += 1;
        }
        if !runs.is_empty() {
            out.push(TableCellRichParagraph {
                runs,
                space_before_pt: p_props.space_before_pt.unwrap_or(0.0),
                space_after_pt: p_props.space_after_pt.unwrap_or(0.0),
                line_spacing_mult: p_props.line_spacing_mult,
                align: p_props.align,
            });
        }
        u16_pos = para_end.saturating_add(1);
    }
    out
}

fn decode_rich_text_datalist_entries(
    rt_table_id: ObjectId,
    all_objs: &BTreeMap<ObjectId, &ArchiveObject>,
) -> Result<BTreeMap<u32, DecodedRichCellEntry>, WireError> {
    let mut out = BTreeMap::new();
    let rt_obj = match all_objs.get(&rt_table_id) {
        Some(o) => *o,
        None => return Ok(out),
    };
    let rt_msg = match rt_obj.primary_message() {
        Some(m) => m,
        None => return Ok(out),
    };
    let mut decoded_rich_paras = 0usize;
    let mut decoded_cell_images = 0usize;
    for ent_b in rt_msg
        .get_all_bytes(3)
        .into_iter()
        .take(MAX_RICH_CELL_TABLE_ENTRIES)
    {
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
                            let cell_image = if decoded_cell_images < MAX_CELL_IMAGE_ENTRIES {
                                let img = decode_rich_cell_inline_image(st_msg, all_objs);
                                if img.is_some() {
                                    decoded_cell_images += 1;
                                }
                                img
                            } else {
                                None
                            };
                            let paragraphs = if decoded_rich_paras < MAX_RICH_CELL_TABLE_ENTRIES {
                                let ps = decode_rich_cell_paragraphs(&text, st_msg, all_objs);
                                if !ps.is_empty() {
                                    decoded_rich_paras += 1;
                                }
                                ps
                            } else {
                                Vec::new()
                            };
                            out.insert(
                                key,
                                DecodedRichCellEntry {
                                    plain_text: text,
                                    paragraphs,
                                    cell_image,
                                },
                            );
                        }
                    }
                }
            }
        }
    }
    Ok(out)
}

fn resolve_referenced_or_inline_payload(
    parent_msg: &RawMessage,
    field_no: u32,
    expected_types: &[u32],
    all_objs: &BTreeMap<ObjectId, &ArchiveObject>,
) -> Option<Vec<u8>> {
    let raw = parent_msg.get_bytes(field_no)?;
    if let Ok(oid) = decode_reference(raw) {
        if let Some(obj) = all_objs.get(&oid) {
            if expected_types.is_empty()
                || obj
                    .primary_type()
                    .is_some_and(|t| expected_types.contains(&t))
            {
                if let Some(m) = obj.primary_message() {
                    return Some(m.encode());
                }
            }
        }
    }
    Some(raw.to_vec())
}

fn find_table_referenced_object<'a>(
    model_msg: &RawMessage,
    target_type: u32,
    all_objs: &'a BTreeMap<ObjectId, &'a ArchiveObject>,
) -> Option<&'a ArchiveObject> {
    for f in &model_msg.fields {
        if let pgx2_wire::FieldValue::LengthDelimited(b) = &f.value {
            if let Ok(oid) = decode_reference(b) {
                if let Some(&obj) = all_objs.get(&oid) {
                    if obj.primary_type() == Some(target_type) {
                        return Some(obj);
                    }
                }
            }
        }
    }
    None
}

fn decode_native_table_aux_context(
    model_msg: &RawMessage,
    all_objs: &BTreeMap<ObjectId, &ArchiveObject>,
    budget: &SecurityBudget,
) -> (
    Option<TableUidMap>,
    Option<HeaderNameLookup>,
    Option<CustomFormatList>,
) {
    let uid_map = find_table_referenced_object(model_msg, MSG_TST_TABLE_UID_MAP, all_objs)
        .and_then(|o| o.primary_message())
        .and_then(|m| decode_table_uid_map_6267(&m.encode(), budget).ok());

    let mut tile_bytes_owned: Vec<Vec<u8>> = Vec::new();
    for obj in all_objs.values() {
        if obj.primary_type() == Some(MSG_TST_HEADER_NAME_MGR_TILE) {
            if let Some(tm) = obj.primary_message() {
                tile_bytes_owned.push(tm.encode());
            }
        }
    }
    let tile_slices: Vec<&[u8]> = tile_bytes_owned.iter().map(|v| v.as_slice()).collect();
    let header_names = all_objs
        .values()
        .find(|o| o.primary_type() == Some(MSG_TST_HEADER_NAME_MGR))
        .and_then(|o| o.primary_message())
        .and_then(|m| decode_header_name_mgr_6366(&m.encode(), &tile_slices, budget).ok());

    let custom_formats = all_objs
        .values()
        .find(|o| o.primary_type() == Some(MSG_TSK_CUSTOM_FORMAT_LIST))
        .and_then(|o| o.primary_message())
        .and_then(|m| decode_custom_format_list_601(&m.encode(), budget).ok());

    (uid_map, header_names, custom_formats)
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
    let native_budget = SecurityBudget::strict_default();
    native_budget
        .check_table_cells(rows.max(1), cols.max(1))
        .map_err(ModelError::Budget)?;
    let is_native_archive = !model_msg
        .get_str(1)?
        .is_some_and(|s| s.starts_with("pgx2-table-"));
    let name = model_msg.get_str(8)?.unwrap_or("").to_string();
    let explicit_hdr = model_msg.get_varint(9).map(|v| v as u32);
    let header_cols = model_msg.get_varint(10).unwrap_or(0) as u32;
    let footer_rows = model_msg.get_varint(11).unwrap_or(0) as u32;
    let repeat_header_rows = model_msg.get_bool(29).unwrap_or_else(|| {
        if is_native_archive {
            false
        } else {
            model_msg.get_bool(12).unwrap_or(true)
        }
    });
    let default_row_height_pt = model_msg.get_f64(16).unwrap_or(22.0).max(18.0) as f32;
    let default_col_w = model_msg.get_f64(17).unwrap_or(140.0) as f32;
    let freeze_header_cols = model_msg
        .get_bool(13)
        .or_else(|| {
            if is_native_archive {
                None
            } else {
                model_msg.get_bool(14).or_else(|| model_msg.get_bool(92))
            }
        })
        .unwrap_or(false);
    let title_enabled = model_msg.get_bool(22).unwrap_or(false);
    let title_border_enabled = model_msg.get_bool(30).unwrap_or(false);
    let title_height_pt = model_msg
        .get_f64(33)
        .or_else(|| model_msg.get_f32(33).map(f64::from))
        .filter(|v| v.is_finite() && *v > 0.0)
        .map(|v| (v as f32).min(200.0))
        .unwrap_or(0.0);

    let ds_msg = RawMessage::decode(
        model_msg
            .get_bytes(4)
            .ok_or(ModelError::CorruptTableGraph)?,
    )?;
    let header_rows = explicit_hdr.unwrap_or(0).min(rows);

    let col_bucket_ids = ds_msg
        .get_bytes(2)
        .map(resolve_header_bucket_ids)
        .unwrap_or_default();
    let (real_col_widths, hidden_cols) = decode_header_buckets_6006(&col_bucket_ids, all_objs)?;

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

    let (uid_map, header_names, custom_formats) =
        decode_native_table_aux_context(model_msg, all_objs, &native_budget);

    let mut formula_map = decode_referenced_or_inline_datalist(&ds_msg, 6, 91, all_objs)?;
    let mut raw_native_formulas: BTreeMap<u32, Vec<u8>> = BTreeMap::new();
    if let Some(f6_bytes) =
        resolve_referenced_or_inline_payload(&ds_msg, 6, &[MSG_TABLE_DATA_LIST], all_objs)
    {
        if let Ok(raw_map) = decode_formula_datalist_f6_raw(&f6_bytes, &native_budget) {
            raw_native_formulas = raw_map;
        }
        let mut fctx = FormulaDecompileContext::at(0, 0);
        fctx.uid_map = uid_map.as_ref();
        fctx.header_names = header_names.as_ref();
        if let Ok(native_formulas) = decode_formula_datalist_f6(&f6_bytes, &fctx, &native_budget) {
            for (k, v) in native_formulas {
                formula_map.entry(k).or_insert(v);
            }
        }
    }

    let format_map = decode_referenced_or_inline_datalist(&ds_msg, 11, 92, all_objs)?;
    let mut native_format_map: BTreeMap<u32, CellDataFormat> = BTreeMap::new();
    let mut native_format_spec_map: BTreeMap<u32, NativeFormatSpec> = BTreeMap::new();
    for fmt_field in [11u32, 22u32] {
        if let Some(fb) = resolve_referenced_or_inline_payload(
            &ds_msg,
            fmt_field,
            &[MSG_TABLE_DATA_LIST],
            all_objs,
        ) {
            if let Ok(decoded_fmts) =
                decode_format_datalist_f11(&fb, custom_formats.as_ref(), &native_budget)
            {
                for (k, spec) in decoded_fmts {
                    native_format_map.insert(k, spec.to_cell_data_format());
                    native_format_spec_map.insert(k, spec);
                }
            }
        }
    }

    let cond_map = decode_referenced_or_inline_datalist(&ds_msg, 12, 93, all_objs)?;
    let mut native_cond_map: BTreeMap<u32, ConditionalFormatRuleSet> = BTreeMap::new();
    if let Some(f12_bytes) =
        resolve_referenced_or_inline_payload(&ds_msg, 12, &[MSG_TABLE_DATA_LIST], all_objs)
    {
        if let Ok(decoded_conds) = decode_conditional_style_datalist_f12_with_resolver(
            &f12_bytes,
            &native_budget,
            |oid| {
                all_objs
                    .get(&ObjectId(oid))
                    .and_then(|o| o.primary_message())
                    .map(|m| m.encode())
            },
            |oid| {
                decode_cell_style_properties_archive(ObjectId(oid), all_objs)
                    .and_then(|p| p.fill_rgba)
                    .or_else(|| {
                        decode_cell_style_extra_archive(ObjectId(oid), all_objs)
                            .and_then(|e| e.fill_spec)
                            .and_then(|fs| fs.representative_rgba())
                    })
            },
            |oid| {
                if let Some(ts) = decode_para_text_style_chain(ObjectId(oid), all_objs) {
                    let mut st = NativeConditionalStyle::default();
                    st.fg_rgba = ts.fg_rgba;
                    st.bold = ts.bold;
                    st.italic = ts.italic;
                    return Some(st);
                }
                resolve_rich_cell_char_style(ObjectId(oid), all_objs).map(|cp| {
                    let mut st = NativeConditionalStyle::default();
                    st.fg_rgba = cp.fg_rgba;
                    st.bold = cp.bold;
                    st.italic = cp.italic;
                    st
                })
            },
        ) {
            for (k, set) in decoded_conds {
                native_cond_map.insert(k, set.to_conditional_format_rule_set());
            }
        }
    }

    let mut control_map: BTreeMap<u32, NativeCellControlSpec> = BTreeMap::new();
    if let Some(f21_bytes) =
        resolve_referenced_or_inline_payload(&ds_msg, 21, &[MSG_TABLE_DATA_LIST], all_objs)
    {
        if let Ok(decoded_controls) =
            decode_control_datalist_f21_with_resolver(&f21_bytes, &native_budget, |oid| {
                all_objs
                    .get(&ObjectId(oid))
                    .filter(|o| {
                        o.primary_type().is_none()
                            || o.primary_type() == Some(MSG_TST_POPUP_MENU_MODEL)
                    })
                    .and_then(|o| o.primary_message())
                    .map(|m| m.encode())
            })
        {
            control_map = decoded_controls;
        }
    }

    let border_map = decode_referenced_or_inline_datalist(&ds_msg, 16, 94, all_objs)?;
    let (cell_style_map, cell_style_extra_map) = decode_style_table_cell_props(&ds_msg, all_objs);
    let text_style_map_f7 = decode_text_style_table_f7(&ds_msg, all_objs);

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
        tile_refs.push((bucket.saturating_mul(tile_size), tid));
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
    let rich_entries = match rich_text_table_id {
        Some(rt_id) => decode_rich_text_datalist_entries(rt_id, all_objs)?,
        None => BTreeMap::new(),
    };
    let rich_texts: BTreeMap<u32, String> = rich_entries
        .iter()
        .map(|(&k, e)| (k, e.plain_text.clone()))
        .collect();

    let mut cells = BTreeMap::new();
    let decode_region_cell_style = |field_no: u32| -> Option<CellStyleProperties> {
        model_msg
            .get_bytes(field_no)
            .and_then(|b| decode_reference(b).ok())
            .and_then(|cid| decode_cell_style_properties_archive(cid, all_objs))
    };
    let fallback_network = model_msg.fields.iter().find_map(|f| {
        if let pgx2_wire::FieldValue::LengthDelimited(b) = &f.value {
            let oid = decode_reference(b).ok()?;
            decode_table_style_network(oid, all_objs)
        } else {
            None
        }
    });
    let body_cell_style = decode_region_cell_style(18)
        .or_else(|| fallback_network.as_ref().and_then(|n| n.body_cell.clone()));
    let header_row_cell_style = decode_region_cell_style(19).or_else(|| {
        fallback_network
            .as_ref()
            .and_then(|n| n.header_row_cell.clone())
    });
    let header_col_cell_style = decode_region_cell_style(20).or_else(|| {
        fallback_network
            .as_ref()
            .and_then(|n| n.header_col_cell.clone())
    });
    let footer_row_cell_style = decode_region_cell_style(21).or_else(|| {
        fallback_network
            .as_ref()
            .and_then(|n| n.footer_row_cell.clone())
    });
    let header_row_bg_rgba = header_row_cell_style.as_ref().and_then(|s| s.fill_rgba);
    let decode_region_text_style = |field_no: u32| -> Option<TableTextStyleSpec> {
        model_msg
            .get_bytes(field_no)
            .and_then(|b| decode_reference(b).ok())
            .and_then(|pid| decode_para_text_style_chain(pid, all_objs))
    };
    let table_style_props = model_msg
        .get_bytes(3)
        .and_then(|b| decode_reference(b).ok())
        .and_then(|tid| decode_table_style_props_6003(tid, all_objs))
        .or_else(|| {
            fallback_network
                .as_ref()
                .and_then(|n| n.table_style.clone())
        });
    let body_text_style = decode_region_text_style(24)
        .or_else(|| fallback_network.as_ref().and_then(|n| n.body_text.clone()));
    let header_row_text_style = decode_region_text_style(25).or_else(|| {
        fallback_network
            .as_ref()
            .and_then(|n| n.header_row_text.clone())
    });
    let header_col_text_style = decode_region_text_style(26).or_else(|| {
        fallback_network
            .as_ref()
            .and_then(|n| n.header_col_text.clone())
    });
    let footer_row_text_style = decode_region_text_style(27).or_else(|| {
        fallback_network
            .as_ref()
            .and_then(|n| n.footer_row_text.clone())
    });
    let header_row_align = header_row_text_style.as_ref().and_then(|t| t.align);
    let decode_region_cell_padding = |field_no: u32| -> Option<[f32; 4]> {
        model_msg
            .get_bytes(field_no)
            .and_then(|b| decode_reference(b).ok())
            .and_then(|sid| decode_cell_style_padding_archive(sid, all_objs))
    };
    let decode_region_cell_extra = |field_no: u32| -> Option<CellStyleExtra> {
        model_msg
            .get_bytes(field_no)
            .and_then(|b| decode_reference(b).ok())
            .and_then(|sid| decode_cell_style_extra_archive(sid, all_objs))
    };
    let body_cell_extra = decode_region_cell_extra(18);
    let hr_cell_extra = decode_region_cell_extra(19);
    let hc_cell_extra = decode_region_cell_extra(20);
    let ft_cell_extra = decode_region_cell_extra(21);
    let title_text_style = model_msg
        .get_bytes(37)
        .and_then(|b| decode_reference(b).ok())
        .filter(|sid| {
            all_objs.get(sid).and_then(|o| o.primary_type()) == Some(crate::MSG_PARA_STYLE)
        })
        .and_then(|sid| decode_para_text_style_chain(sid, all_objs))
        .or_else(|| decode_region_text_style(23))
        .or_else(|| {
            fallback_network
                .as_ref()
                .and_then(|n| n.table_name_text_style.clone())
        });
    let (title_shape_fill, title_shape_stroke) = model_msg
        .get_bytes(37)
        .and_then(|b| decode_reference(b).ok())
        .filter(|sid| {
            all_objs.get(sid).and_then(|o| o.primary_type()) == Some(crate::MSG_SHAPE_STYLE)
        })
        .or_else(|| {
            model_msg
                .get_bytes(28)
                .and_then(|b| decode_reference(b).ok())
        })
        .map(|sid| decode_shape_style_fill_and_stroke(sid, all_objs))
        .unwrap_or((
            fallback_network
                .as_ref()
                .and_then(|n| n.table_name_fill_rgba),
            fallback_network.as_ref().and_then(|n| n.table_name_stroke),
        ));
    let style_network =
        TableStyleNetwork {
            body_text: body_text_style,
            header_row_text: header_row_text_style,
            header_col_text: header_col_text_style,
            footer_row_text: footer_row_text_style,
            body_cell: body_cell_style.clone(),
            header_row_cell: header_row_cell_style.clone(),
            header_col_cell: header_col_cell_style.clone(),
            footer_row_cell: footer_row_cell_style.clone(),
            table_style: table_style_props.clone(),
            body_cell_padding: body_cell_extra
                .as_ref()
                .and_then(|e| e.padding_pt)
                .or_else(|| decode_region_cell_padding(18))
                .or_else(|| fallback_network.as_ref().and_then(|n| n.body_cell_padding)),
            header_row_cell_padding: hr_cell_extra
                .as_ref()
                .and_then(|e| e.padding_pt)
                .or_else(|| decode_region_cell_padding(19))
                .or_else(|| {
                    fallback_network
                        .as_ref()
                        .and_then(|n| n.header_row_cell_padding)
                }),
            header_col_cell_padding: hc_cell_extra
                .as_ref()
                .and_then(|e| e.padding_pt)
                .or_else(|| decode_region_cell_padding(20))
                .or_else(|| {
                    fallback_network
                        .as_ref()
                        .and_then(|n| n.header_col_cell_padding)
                }),
            footer_row_cell_padding: ft_cell_extra
                .as_ref()
                .and_then(|e| e.padding_pt)
                .or_else(|| decode_region_cell_padding(21))
                .or_else(|| {
                    fallback_network
                        .as_ref()
                        .and_then(|n| n.footer_row_cell_padding)
                }),
            body_cell_text_wrap: body_cell_extra
                .as_ref()
                .and_then(|e| e.text_wrap)
                .or_else(|| {
                    fallback_network
                        .as_ref()
                        .and_then(|n| n.body_cell_text_wrap)
                }),
            header_row_cell_text_wrap: hr_cell_extra.as_ref().and_then(|e| e.text_wrap).or_else(
                || {
                    fallback_network
                        .as_ref()
                        .and_then(|n| n.header_row_cell_text_wrap)
                },
            ),
            header_col_cell_text_wrap: hc_cell_extra.as_ref().and_then(|e| e.text_wrap).or_else(
                || {
                    fallback_network
                        .as_ref()
                        .and_then(|n| n.header_col_cell_text_wrap)
                },
            ),
            footer_row_cell_text_wrap: ft_cell_extra.as_ref().and_then(|e| e.text_wrap).or_else(
                || {
                    fallback_network
                        .as_ref()
                        .and_then(|n| n.footer_row_cell_text_wrap)
                },
            ),
            body_cell_fill_spec: body_cell_extra.and_then(|e| e.fill_spec).or_else(|| {
                fallback_network
                    .as_ref()
                    .and_then(|n| n.body_cell_fill_spec.clone())
            }),
            header_row_cell_fill_spec: hr_cell_extra.and_then(|e| e.fill_spec).or_else(|| {
                fallback_network
                    .as_ref()
                    .and_then(|n| n.header_row_cell_fill_spec.clone())
            }),
            header_col_cell_fill_spec: hc_cell_extra.and_then(|e| e.fill_spec).or_else(|| {
                fallback_network
                    .as_ref()
                    .and_then(|n| n.header_col_cell_fill_spec.clone())
            }),
            footer_row_cell_fill_spec: ft_cell_extra.and_then(|e| e.fill_spec).or_else(|| {
                fallback_network
                    .as_ref()
                    .and_then(|n| n.footer_row_cell_fill_spec.clone())
            }),
            cell_text_wraps: BTreeMap::new(),
            cell_paddings: BTreeMap::new(),
            cell_fill_specs: BTreeMap::new(),
            table_name_text_style: title_text_style.clone(),
            table_name_fill_rgba: title_shape_fill,
            table_name_stroke: title_shape_stroke,
            rich_paragraphs: BTreeMap::new(),
            cell_images: BTreeMap::new(),
        };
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
        hidden_cols,
        extra_tile_ids,
        floating_pos_pt,
        legacy_style: model_msg.get_bool(95).unwrap_or(false),
        style_network: Some(Box::new(style_network)),
        cell_text_styles: BTreeMap::new(),
        title_enabled,
        title_border_enabled,
        title_height_pt,
        title_text_style,
        cell_controls: BTreeMap::new(),
        formula_error_cells: BTreeMap::new(),
        native_formats: BTreeMap::new(),
        is_native_archive,
    };
    decode_stroke_layers_into_borders(
        model_msg,
        rows,
        cols,
        all_objs,
        &native_budget,
        &mut ext.borders,
    );
    if !text_style_map_f7.is_empty() {
        if let Some(default_ts) = text_style_map_f7.values().next() {
            if let Some(ref mut net) = ext.style_network {
                if net.body_text.is_none() {
                    net.body_text = Some(default_ts.clone());
                }
            }
        }
    }

    let mut explicit_va_cells = std::collections::BTreeSet::new();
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
                        &rich_entries,
                        &formula_map,
                        &raw_native_formulas,
                        uid_map.as_ref(),
                        header_names.as_ref(),
                        &native_budget,
                        &format_map,
                        &native_format_map,
                        &native_format_spec_map,
                        &cond_map,
                        &native_cond_map,
                        &control_map,
                        &border_map,
                        &cell_style_map,
                        &cell_style_extra_map,
                        &text_style_map_f7,
                        &mut cells,
                        &mut ext,
                        &mut explicit_va_cells,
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
        if let Some(bg) = sp.fill_rgba.filter(|&c| (c & 0xFF) > 0) {
            let entry = ext.rich_styles.entry((r, c)).or_default();
            if entry.bg_rgba.is_none() {
                entry.bg_rgba = Some(bg);
            }
        }
        if let Some(va) = sp.vert_align {
            if !explicit_va_cells.contains(&(r, c)) {
                let entry = ext.rich_styles.entry((r, c)).or_default();
                entry.vert_align = va;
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
            let body_end = rows.saturating_sub(footer_rows);
            for r in header_rows.min(rows)..body_end {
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

    if let Some(f13_bytes) = resolve_referenced_or_inline_payload(&ds_msg, 13, &[], all_objs) {
        if let Ok(merge_map) =
            decode_merge_region_map_f13(&f13_bytes, rows, cols, uid_map.as_ref(), &native_budget)
        {
            for region in merge_map.regions {
                let entry = cells
                    .entry((region.start_row, region.start_col))
                    .or_default();
                entry.row_span = region.row_span.max(1);
                entry.col_span = region.col_span.max(1);
            }
        }
    }

    if let Some(f47_bytes) = model_msg.get_bytes(47) {
        if let Ok(merge_owner) = RawMessage::decode(f47_bytes) {
            if let Some(map_bytes) = merge_owner.get_bytes(2) {
                if let Ok(map_msg) = RawMessage::decode(map_bytes) {
                    for ent_b in map_msg.get_all_bytes(3).into_iter().take(4_096) {
                        let Ok(ent) = RawMessage::decode(ent_b) else {
                            continue;
                        };
                        let Some(f2_b) = ent.get_bytes(2) else {
                            continue;
                        };
                        let Ok(formula_wrap) = RawMessage::decode(f2_b) else {
                            continue;
                        };
                        let Some(ast_b) = formula_wrap.get_bytes(1) else {
                            continue;
                        };
                        let Ok(ast) = RawMessage::decode(ast_b) else {
                            continue;
                        };
                        for node_b in ast.get_all_bytes(1) {
                            let Ok(node) = RawMessage::decode(node_b) else {
                                continue;
                            };
                            let Some(range_b) = node.get_bytes(40) else {
                                continue;
                            };
                            let Ok(range) = RawMessage::decode(range_b) else {
                                continue;
                            };
                            let col_span_pair = range
                                .get_bytes(3)
                                .and_then(|b| RawMessage::decode(b).ok())
                                .and_then(|cm| {
                                    let c0 = cm.get_varint(1)? as u32;
                                    let c1 = cm.get_varint(2).map(|v| v as u32).unwrap_or(c0);
                                    Some((c0, c1))
                                });
                            let row_span_pair = range
                                .get_bytes(4)
                                .and_then(|b| RawMessage::decode(b).ok())
                                .and_then(|rm| {
                                    let r0 = rm.get_varint(1)? as u32;
                                    let r1 = rm.get_varint(2).map(|v| v as u32).unwrap_or(r0);
                                    Some((r0, r1))
                                });
                            if let (Some((c0, c1)), Some((r0, r1))) = (col_span_pair, row_span_pair)
                            {
                                if r0 < rows && c0 < cols && r1 >= r0 && c1 >= c0 {
                                    let r_span = (r1 - r0 + 1).min(rows - r0) as u16;
                                    let c_span = (c1 - c0 + 1).min(cols - c0) as u16;
                                    if r_span > 1 || c_span > 1 {
                                        let entry = cells.entry((r0, c0)).or_default();
                                        entry.row_span = entry.row_span.max(r_span);
                                        entry.col_span = entry.col_span.max(c_span);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let mut native_row_vis = RowVisibilityBitset::new_all_visible(rows);
    let mut native_col_vis = RowVisibilityBitset::new_all_visible(cols);
    let mut has_native_row_vis = false;
    let mut has_native_col_vis = false;

    if let Some(hs_obj) =
        find_table_referenced_object(model_msg, MSG_TST_HIDDEN_STATE_FORMULA_OWNER, all_objs)
    {
        if let Some(hs_msg) = hs_obj.primary_message() {
            if let Ok(hs) = decode_hidden_state_6204(
                &hs_msg.encode(),
                rows,
                cols,
                uid_map.as_ref(),
                &native_budget,
            ) {
                native_row_vis = combine_row_visibility(&native_row_vis, &hs.row_visibility);
                native_col_vis = combine_row_visibility(&native_col_vis, &hs.col_visibility);
                has_native_row_vis = true;
                has_native_col_vis = true;
            }
        }
    }
    if let Some(fs_obj) =
        find_table_referenced_object(model_msg, MSG_TST_TABLE_FILTER_SET, all_objs)
    {
        if let Some(fs_msg) = fs_obj.primary_message() {
            if let Ok(fs) =
                decode_table_filter_set_6220(&fs_msg.encode(), uid_map.as_ref(), &native_budget)
            {
                if fs.is_enabled && !fs.rules.is_empty() {
                    let filter_vis =
                        fs.evaluate_row_visibility(rows, header_rows, ext.footer_rows, |r, c| {
                            ext.typed_values
                                .get(&(r, c))
                                .cloned()
                                .or_else(|| cells.get(&(r, c)).map(|tc| tc.value.to_calc_value()))
                                .unwrap_or(CalcValue::Empty)
                        });
                    native_row_vis = combine_row_visibility(&native_row_vis, &filter_vis);
                    has_native_row_vis = true;
                }
            }
        }
    }
    if has_native_row_vis {
        for r in 0..rows {
            if !native_row_vis.is_visible(r) {
                ext.hidden_rows.push(r);
            }
        }
        ext.hidden_rows.sort_unstable();
        ext.hidden_rows.dedup();
    }
    if has_native_col_vis {
        for c in 0..cols {
            if !native_col_vis.is_visible(c) {
                ext.hidden_cols.push(c);
            }
        }
        ext.hidden_cols.sort_unstable();
        ext.hidden_cols.dedup();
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

#[cfg(test)]
mod rich_cell_cap_tests {
    use super::*;

    #[test]
    fn decode_rich_text_datalist_entries_enforces_entry_and_image_caps() {
        let mut storage_msg = RawMessage::default();
        storage_msg.set_bytes(3, b"hello".to_vec());
        let storage_obj =
            ArchiveObject::new_single(ObjectId(500), MSG_STORAGE, vec![1, 0, 0], storage_msg);
        let mut payload_msg = RawMessage::default();
        let mut sref = RawMessage::default();
        sref.set_varint(1, 500);
        payload_msg.set_bytes(1, sref.encode());
        let payload_obj = ArchiveObject::new_single(
            ObjectId(501),
            MSG_TABLE_RICH_PAYLOAD,
            vec![1, 0, 0],
            payload_msg,
        );

        let mut rt_msg = RawMessage::default();
        let total_entries = (MAX_RICH_CELL_TABLE_ENTRIES as u64) + 32;
        let mut items = Vec::with_capacity(total_entries as usize);
        for k in 1..=total_entries {
            let mut ent = RawMessage::default();
            ent.set_varint(1, k);
            let mut pref = RawMessage::default();
            pref.set_varint(1, 501);
            ent.set_bytes(9, pref.encode());
            items.push(ent.encode());
        }
        rt_msg.replace_repeated_bytes(3, items);
        let rt_obj = ArchiveObject::new_single(ObjectId(502), 6005, vec![1, 0, 0], rt_msg);

        let mut all_objs: BTreeMap<ObjectId, &ArchiveObject> = BTreeMap::new();
        all_objs.insert(ObjectId(500), &storage_obj);
        all_objs.insert(ObjectId(501), &payload_obj);
        all_objs.insert(ObjectId(502), &rt_obj);

        let decoded = decode_rich_text_datalist_entries(ObjectId(502), &all_objs)
            .expect("bounded rich text datalist decode");
        assert!(
            decoded.len() <= MAX_RICH_CELL_TABLE_ENTRIES,
            "decoded rich entries {} exceeded cap {}",
            decoded.len(),
            MAX_RICH_CELL_TABLE_ENTRIES
        );
        let image_count = decoded.values().filter(|e| e.cell_image.is_some()).count();
        assert!(image_count <= MAX_CELL_IMAGE_ENTRIES);
    }

    #[test]
    fn stroke_layers_mirror_shared_interior_edges_and_reject_oob_bounds() {
        let mut pattern_msg = RawMessage::default();
        pattern_msg.set_varint(1, 0);
        let mut stroke_msg = RawMessage::default();
        stroke_msg.set_f32(2, 0.0);
        stroke_msg.set_bytes(6, pattern_msg.encode());
        let mut run_msg = RawMessage::default();
        run_msg.set_varint(1, 0);
        run_msg.set_varint(2, 1);
        run_msg.set_bytes(3, stroke_msg.encode());
        run_msg.set_varint(4, 10);
        let mut layer_msg = RawMessage::default();
        layer_msg.set_varint(1, 0);
        layer_msg.replace_repeated_bytes(2, vec![run_msg.encode()]);
        let layer_obj = ArchiveObject::new_single(
            ObjectId(701),
            MSG_TST_STROKE_LAYER_6201,
            vec![1, 0, 0],
            layer_msg,
        );
        let mut sidecar_msg = RawMessage::default();
        let mut lref = RawMessage::default();
        lref.set_varint(1, 701);
        sidecar_msg.replace_repeated_bytes(5, vec![lref.encode()]);
        let sidecar_obj = ArchiveObject::new_single(
            ObjectId(700),
            MSG_TST_STROKE_SIDECAR_6246,
            vec![1, 0, 0],
            sidecar_msg,
        );
        let mut model_msg = RawMessage::default();
        let mut sc_ref = RawMessage::default();
        sc_ref.set_varint(1, 700);
        model_msg.set_bytes(49, sc_ref.encode());

        let mut all_objs: BTreeMap<ObjectId, &ArchiveObject> = BTreeMap::new();
        all_objs.insert(ObjectId(700), &sidecar_obj);
        all_objs.insert(ObjectId(701), &layer_obj);

        let budget = SecurityBudget::strict_default();
        let mut borders = BTreeMap::new();
        decode_stroke_layers_into_borders(&model_msg, 2, 2, &all_objs, &budget, &mut borders);
        assert_eq!(
            borders.get(&(0, 0)).and_then(|b| b.right).map(|e| e.style),
            Some(BorderLineStyle::None),
            "right border of cell (0,0) must decode None"
        );
        assert_eq!(
            borders.get(&(0, 1)).and_then(|b| b.left).map(|e| e.style),
            Some(BorderLineStyle::None),
            "explicit None interior border must mirror to adjacent cell (0,1) left edge"
        );

        let mut oob_borders = BTreeMap::new();
        decode_stroke_layers_into_borders(&model_msg, 1, 1, &all_objs, &budget, &mut oob_borders);
        assert!(
            !oob_borders.contains_key(&(0, 1)),
            "mirror must never emit out-of-bounds neighbor cells"
        );
    }

    #[test]
    fn shared_border_grid_resolves_highest_signed_order_and_tsd_stroke_variants() {
        let thick_low = BorderStroke::solid(3.0, 0xFF00_00FF);
        let thin_high = BorderStroke::solid(0.5, 0x0000_FFFF);

        let mut run_bottom = RawMessage::default();
        run_bottom.set_varint(1, 0);
        run_bottom.set_varint(2, 2);
        run_bottom.set_bytes(3, encode_tsd_stroke_archive(thick_low));
        run_bottom.set_varint(4, (-2i32) as u64);
        let mut bot_layer_msg = RawMessage::default();
        bot_layer_msg.set_varint(1, 0);
        bot_layer_msg.replace_repeated_bytes(2, vec![run_bottom.encode()]);
        let bot_layer_obj = ArchiveObject::new_single(
            ObjectId(711),
            MSG_TST_STROKE_LAYER_6201,
            vec![1, 0, 5],
            bot_layer_msg,
        );

        let mut run_top = RawMessage::default();
        run_top.set_varint(1, 0);
        run_top.set_varint(2, 2);
        run_top.set_bytes(3, encode_tsd_stroke_archive(thin_high));
        run_top.set_varint(4, 1);
        let mut top_layer_msg = RawMessage::default();
        top_layer_msg.set_varint(1, 1);
        top_layer_msg.replace_repeated_bytes(2, vec![run_top.encode()]);
        let top_layer_obj = ArchiveObject::new_single(
            ObjectId(712),
            MSG_TST_STROKE_LAYER_6201,
            vec![1, 0, 5],
            top_layer_msg,
        );

        let mut sidecar_msg = RawMessage::default();
        sidecar_msg.set_varint(2, 2);
        sidecar_msg.set_varint(3, 2);
        sidecar_msg.replace_repeated_bytes(7, vec![encode_reference(ObjectId(711))]);
        sidecar_msg.replace_repeated_bytes(6, vec![encode_reference(ObjectId(712))]);
        let sidecar_obj = ArchiveObject::new_single(
            ObjectId(710),
            MSG_TST_STROKE_SIDECAR_6246,
            vec![1, 0, 5],
            sidecar_msg,
        );
        let mut model_msg = RawMessage::default();
        model_msg.set_bytes(49, encode_reference(ObjectId(710)));

        let mut all_objs: BTreeMap<ObjectId, &ArchiveObject> = BTreeMap::new();
        all_objs.insert(ObjectId(710), &sidecar_obj);
        all_objs.insert(ObjectId(711), &bot_layer_obj);
        all_objs.insert(ObjectId(712), &top_layer_obj);

        let budget = SecurityBudget::strict_default();
        let mut borders = BTreeMap::new();
        decode_stroke_layers_into_borders(&model_msg, 2, 2, &all_objs, &budget, &mut borders);
        assert_eq!(borders.get(&(0, 0)).and_then(|b| b.bottom), Some(thin_high));
        assert_eq!(borders.get(&(1, 0)).and_then(|b| b.top), Some(thin_high));

        let mut huge_borders = BTreeMap::new();
        decode_stroke_layers_into_borders(
            &model_msg,
            100_000,
            100_000,
            &all_objs,
            &budget,
            &mut huge_borders,
        );
        assert!(huge_borders.is_empty());

        let dbl_bytes = encode_tsd_stroke_archive(BorderStroke::double(2.0, 0x1122_33FF));
        let dbl_det = decode_tsd_stroke_archive_detailed(&dbl_bytes).unwrap();
        assert_eq!(dbl_det.stroke.style, BorderLineStyle::Double);
        assert!(dbl_det.is_double);

        let dot_bytes = encode_tsd_stroke_archive(BorderStroke {
            style: BorderLineStyle::Dotted,
            width_pt: 1.0,
            rgba: 0x3344_55FF,
        });
        let dot_det = decode_tsd_stroke_archive_detailed(&dot_bytes).unwrap();
        assert_eq!(dot_det.stroke.style, BorderLineStyle::Dotted);
        assert_eq!(dot_det.cap, 1);
        assert_eq!(dot_det.dash_pattern_pt.len(), 2);

        let mut tbl = PagesTable::new(
            ObjectId(800),
            ObjectId(801),
            ObjectId(802),
            ObjectId(803),
            ObjectId(804),
            0,
            "HiddenCols",
            2,
            3,
        );
        tbl.ext.hidden_cols = vec![1];
        let objs = encode_table_archive_objects(&tbl);
        let obj_map: BTreeMap<ObjectId, &ArchiveObject> = objs.iter().map(|o| (o.id, o)).collect();
        let reopened =
            decode_table_from_info_object(ObjectId(800), ObjectId(801), 0, None, &obj_map)
                .unwrap()
                .unwrap();
        assert_eq!(reopened.ext.hidden_cols, vec![1]);
    }

    #[test]
    fn real_native_invoice_table_decodes_tsce_formulas_and_filter_footer_arg() {
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/samples/native_pages/native_invoice_live_formulas_table.pages");
        if let Ok(bytes) = std::fs::read(&fixture) {
            let mut doc = crate::PagesDocument::open_zip_bytes(&bytes).unwrap();
            let tables = doc.tables().unwrap();
            assert!(!tables.is_empty());
            let inv = tables
                .iter()
                .find(|t| t.ext.formulas.values().any(|f| f.contains("SUM(")))
                .expect("native invoice table must decode native TSCE SUM formula");
            assert!(
                inv.ext.formulas.values().any(|f| f.contains("IF(")),
                "native invoice table must decode native TSCE IF formula, got: {:?}",
                inv.ext.formulas
            );
            assert!(
                inv.ext.formulas.values().any(|f| f.contains("AVERAGE(")),
                "native invoice table must decode native TSCE AVERAGE formula, got: {:?}",
                inv.ext.formulas
            );
        }

        let mut rule = RawMessage::default();
        rule.set_varint(1, 0);
        rule.set_varint(2, 3);
        rule.set_f64(3, 100.0);
        let mut fset = RawMessage::default();
        fset.set_varint(1, 0);
        fset.set_bool(2, true);
        fset.replace_repeated_bytes(4, vec![rule.encode()]);
        let fs =
            decode_table_filter_set_6220(&fset.encode(), None, &SecurityBudget::strict_default())
                .unwrap();
        let vals = [0.0, 50.0, 200.0, 10.0, 0.0];
        let vis = fs.evaluate_row_visibility(5, 1, 1, |r, _| CalcValue::Number(vals[r as usize]));
        assert!(vis.is_visible(0));
        assert!(!vis.is_visible(1));
        assert!(vis.is_visible(2));
        assert!(!vis.is_visible(3));
        assert!(vis.is_visible(4));
    }

    #[test]
    fn p1_6_and_p2_5_headers_title_cell_props_controls_cond_and_native_cache_preservation() {
        let mut title_char = RawMessage::default();
        title_char.set_bool(1, true);
        title_char.set_f32(3, 16.0);
        let mut title_para_msg = RawMessage::default();
        title_para_msg.set_bytes(11, title_char.encode());
        let title_para_obj = ArchiveObject::new_single(
            ObjectId(910),
            crate::MSG_PARA_STYLE,
            vec![1, 0, 5],
            title_para_msg,
        );

        let mut cond_cell_fill = RawMessage::default();
        cond_cell_fill.set_bytes(
            1,
            crate::RgbaColor {
                r: 220,
                g: 252,
                b: 231,
                a: 255,
            }
            .to_tsp_color_bytes(),
        );
        let mut cond_cell_props = RawMessage::default();
        cond_cell_props.set_bytes(1, cond_cell_fill.encode());
        let mut cond_cell_style_msg = RawMessage::default();
        cond_cell_style_msg.set_bytes(11, cond_cell_props.encode());
        let cond_cell_style_obj = ArchiveObject::new_single(
            ObjectId(911),
            MSG_TABLE_CELL_STYLE,
            vec![1, 0, 5],
            cond_cell_style_msg,
        );

        let mut cond_text_char = RawMessage::default();
        cond_text_char.set_bool(1, true);
        cond_text_char.set_bytes(
            7,
            crate::RgbaColor {
                r: 22,
                g: 101,
                b: 52,
                a: 255,
            }
            .to_tsp_color_bytes(),
        );
        let mut cond_text_style_msg = RawMessage::default();
        cond_text_style_msg.set_bytes(11, cond_text_char.encode());
        let cond_text_style_obj = ArchiveObject::new_single(
            ObjectId(912),
            crate::MSG_PARA_STYLE,
            vec![1, 0, 5],
            cond_text_style_msg,
        );

        let mut cell0_pad = RawMessage::default();
        cell0_pad.set_f32(1, 6.0);
        cell0_pad.set_f32(2, 2.0);
        cell0_pad.set_f32(3, 8.0);
        cell0_pad.set_f32(4, 3.0);
        let mut stop0 = RawMessage::default();
        stop0.set_bytes(
            1,
            crate::RgbaColor {
                r: 255,
                g: 0,
                b: 0,
                a: 255,
            }
            .to_tsp_color_bytes(),
        );
        stop0.set_f32(2, 0.0);
        stop0.set_f32(3, 0.5);
        let mut stop1 = RawMessage::default();
        stop1.set_bytes(
            1,
            crate::RgbaColor {
                r: 0,
                g: 0,
                b: 255,
                a: 255,
            }
            .to_tsp_color_bytes(),
        );
        stop1.set_f32(2, 1.0);
        stop1.set_f32(3, 0.5);
        let mut grad = RawMessage::default();
        grad.set_varint(1, 0);
        grad.replace_repeated_bytes(2, vec![stop0.encode(), stop1.encode()]);
        grad.set_f32(3, 0.9);
        grad.set_f32(5, 45.0);
        let mut grad_fill = RawMessage::default();
        grad_fill.set_bytes(2, grad.encode());
        let mut cell0_props = RawMessage::default();
        cell0_props.set_bytes(1, grad_fill.encode());
        cell0_props.set_bool(2, false);
        cell0_props.set_bytes(9, cell0_pad.encode());
        let mut cell0_style_msg = RawMessage::default();
        cell0_style_msg.set_bytes(11, cell0_props.encode());
        let cell0_style_obj = ArchiveObject::new_single(
            ObjectId(913),
            MSG_TABLE_CELL_STYLE,
            vec![1, 0, 5],
            cell0_style_msg,
        );

        let mut img_ref = RawMessage::default();
        img_ref.set_varint(1, 42);
        let mut img_sz = RawMessage::default();
        img_sz.set_f32(1, 64.0);
        img_sz.set_f32(2, 64.0);
        let mut img_fill_inner = RawMessage::default();
        img_fill_inner.set_varint(2, 2);
        img_fill_inner.set_bytes(4, img_sz.encode());
        img_fill_inner.set_bytes(6, img_ref.encode());
        let mut img_fill = RawMessage::default();
        img_fill.set_bytes(3, img_fill_inner.encode());
        let mut cell1_props = RawMessage::default();
        cell1_props.set_bytes(1, img_fill.encode());
        let mut cell1_style_msg = RawMessage::default();
        cell1_style_msg.set_bytes(11, cell1_props.encode());
        let cell1_style_obj = ArchiveObject::new_single(
            ObjectId(914),
            MSG_TABLE_CELL_STYLE,
            vec![1, 0, 5],
            cell1_style_msg,
        );

        let mut style_e1 = RawMessage::default();
        style_e1.set_varint(1, 1);
        style_e1.set_bytes(4, encode_reference(ObjectId(913)));
        let mut style_e2 = RawMessage::default();
        style_e2.set_varint(1, 2);
        style_e2.set_bytes(4, encode_reference(ObjectId(914)));
        let mut style_dl_msg = RawMessage::default();
        style_dl_msg.replace_repeated_bytes(3, vec![style_e1.encode(), style_e2.encode()]);
        let style_dl_obj = ArchiveObject::new_single(
            ObjectId(915),
            MSG_TABLE_DATA_LIST,
            vec![1, 0, 5],
            style_dl_msg,
        );

        let mut ast_num = RawMessage::default();
        ast_num.set_varint(1, 17);
        ast_num.set_f64(4, 100.0);
        let mut ast_arr = RawMessage::default();
        ast_arr.replace_repeated_bytes(1, vec![ast_num.encode()]);
        let mut ast_formula = RawMessage::default();
        ast_formula.set_bytes(1, ast_arr.encode());
        let mut cond_pred = RawMessage::default();
        cond_pred.set_bytes(1, ast_formula.encode());
        cond_pred.set_varint(2, 3);
        let mut cond_rule = RawMessage::default();
        cond_rule.set_bytes(1, cond_pred.encode());
        cond_rule.set_bytes(2, encode_reference(ObjectId(911)));
        cond_rule.set_bytes(3, encode_reference(ObjectId(912)));
        let mut cond_set_msg = RawMessage::default();
        cond_set_msg.set_varint(1, 1);
        cond_set_msg.replace_repeated_bytes(3, vec![cond_rule.encode()]);
        let cond_set_obj =
            ArchiveObject::new_single(ObjectId(916), 6014, vec![1, 0, 5], cond_set_msg);

        let mut cond_dl_e = RawMessage::default();
        cond_dl_e.set_varint(1, 1);
        cond_dl_e.set_bytes(8, encode_reference(ObjectId(916)));
        let mut cond_dl_msg = RawMessage::default();
        cond_dl_msg.replace_repeated_bytes(3, vec![cond_dl_e.encode()]);
        let cond_dl_obj = ArchiveObject::new_single(
            ObjectId(917),
            MSG_TABLE_DATA_LIST,
            vec![1, 0, 5],
            cond_dl_msg,
        );

        let mut nil_item = RawMessage::default();
        nil_item.set_varint(1, 0);
        let mut str_v = RawMessage::default();
        str_v.set_str(1, "Approved");
        let mut str_item = RawMessage::default();
        str_item.set_varint(1, 4);
        str_item.set_bytes(5, str_v.encode());
        let mut popup_msg = RawMessage::default();
        popup_msg.replace_repeated_bytes(1, vec![nil_item.encode(), str_item.encode()]);
        let popup_obj = ArchiveObject::new_single(
            ObjectId(918),
            MSG_TST_POPUP_MENU_MODEL,
            vec![1, 0, 5],
            popup_msg,
        );

        let mut ctrl_popup_spec = RawMessage::default();
        ctrl_popup_spec.set_varint(1, 7);
        ctrl_popup_spec.set_bytes(6, encode_reference(ObjectId(918)));
        ctrl_popup_spec.set_bool(7, true);
        let mut ctrl_dl_e = RawMessage::default();
        ctrl_dl_e.set_varint(1, 1);
        ctrl_dl_e.set_bytes(10, ctrl_popup_spec.encode());
        let mut ctrl_dl_msg = RawMessage::default();
        ctrl_dl_msg.replace_repeated_bytes(3, vec![ctrl_dl_e.encode()]);
        let ctrl_dl_obj = ArchiveObject::new_single(
            ObjectId(919),
            MSG_TABLE_DATA_LIST,
            vec![1, 0, 5],
            ctrl_dl_msg,
        );

        let make_native_cell = |kind: u8, flags: u32, payload: &[u8]| -> Vec<u8> {
            let mut out = Vec::with_capacity(12 + payload.len());
            out.push(5);
            out.push(kind);
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&flags.to_le_bytes());
            out.extend_from_slice(payload);
            out
        };

        let mut p0 = Vec::new();
        p0.extend_from_slice(&250.0f64.to_le_bytes());
        p0.extend_from_slice(&1u32.to_le_bytes());
        p0.extend_from_slice(&1u32.to_le_bytes());
        let c0 = make_native_cell(
            2,
            pgx2_table::BNC_FLAG_NUMBER_F64
                | pgx2_table::BNC_FLAG_STYLE_KEY
                | pgx2_table::BNC_NATIVE_FLAG_COND_STYLE,
            &p0,
        );

        let mut p1 = Vec::new();
        p1.extend_from_slice(&1.0f64.to_le_bytes());
        p1.extend_from_slice(&2u32.to_le_bytes());
        p1.extend_from_slice(&1u32.to_le_bytes());
        let c1 = make_native_cell(
            2,
            pgx2_table::BNC_FLAG_NUMBER_F64
                | pgx2_table::BNC_FLAG_STYLE_KEY
                | pgx2_table::BNC_NATIVE_FLAG_CONTROL,
            &p1,
        );

        let mut p2 = Vec::new();
        p2.extend_from_slice(&2.0f64.to_le_bytes());
        p2.extend_from_slice(&9u32.to_le_bytes());
        let c2 = make_native_cell(
            8,
            pgx2_table::BNC_FLAG_NUMBER_F64 | pgx2_table::BNC_NATIVE_FLAG_FORMULA_ERROR,
            &p2,
        );

        let mut row_buf = Vec::new();
        let off0 = row_buf.len() as u16;
        row_buf.extend_from_slice(&c0);
        let off1 = row_buf.len() as u16;
        row_buf.extend_from_slice(&c1);
        let off2 = row_buf.len() as u16;
        row_buf.extend_from_slice(&c2);
        let mut offsets = Vec::new();
        offsets.extend_from_slice(&off0.to_le_bytes());
        offsets.extend_from_slice(&off1.to_le_bytes());
        offsets.extend_from_slice(&off2.to_le_bytes());

        let mut row_msg = RawMessage::default();
        row_msg.set_varint(1, 0);
        row_msg.set_bytes(6, row_buf);
        row_msg.set_bytes(7, offsets);
        let mut tile_msg = RawMessage::default();
        tile_msg.replace_repeated_bytes(5, vec![row_msg.encode()]);
        let tile_obj =
            ArchiveObject::new_single(ObjectId(920), MSG_TABLE_TILE, vec![1, 0, 5], tile_msg);

        let str_obj = ArchiveObject::new_single(
            ObjectId(921),
            MSG_TABLE_DATA_LIST,
            vec![1, 0, 5],
            RawMessage::default(),
        );

        let mut te = RawMessage::default();
        te.set_varint(1, 0);
        te.set_bytes(2, encode_reference(ObjectId(920)));
        let mut ts = RawMessage::default();
        ts.replace_repeated_bytes(1, vec![te.encode()]);
        ts.set_varint(2, 256);

        let mut ds = RawMessage::default();
        ds.set_bytes(3, ts.encode());
        ds.set_bytes(4, encode_reference(ObjectId(921)));
        ds.set_bytes(5, encode_reference(ObjectId(915)));
        ds.set_bytes(12, encode_reference(ObjectId(917)));
        ds.set_bytes(21, encode_reference(ObjectId(919)));

        let mut model_msg = RawMessage::default();
        model_msg.set_str(1, "AABBCCDD-1122-3344-5566-77889900AABB");
        model_msg.set_bytes(4, ds.encode());
        model_msg.set_varint(6, 1);
        model_msg.set_varint(7, 3);
        model_msg.set_str(8, "Native Budget Table");
        model_msg.set_varint(9, 1);
        model_msg.set_bool(12, true);
        model_msg.set_bool(13, true);
        model_msg.set_varint(14, 4);
        model_msg.set_bool(22, true);
        model_msg.set_bool(29, false);
        model_msg.set_bool(30, true);
        model_msg.set_f64(33, 28.0);
        model_msg.set_bytes(37, encode_reference(ObjectId(910)));
        let model_obj =
            ArchiveObject::new_single(ObjectId(922), MSG_TABLE_MODEL, vec![1, 0, 5], model_msg);

        let mut info_msg = RawMessage::default();
        info_msg.set_bytes(2, encode_reference(ObjectId(922)));
        let info_obj =
            ArchiveObject::new_single(ObjectId(923), MSG_TABLE_INFO, vec![1, 0, 5], info_msg);

        let mut all_objs: BTreeMap<ObjectId, &ArchiveObject> = BTreeMap::new();
        for o in [
            &title_para_obj,
            &cond_cell_style_obj,
            &cond_text_style_obj,
            &cell0_style_obj,
            &cell1_style_obj,
            &style_dl_obj,
            &cond_set_obj,
            &cond_dl_obj,
            &popup_obj,
            &ctrl_dl_obj,
            &tile_obj,
            &str_obj,
            &model_obj,
            &info_obj,
        ] {
            all_objs.insert(o.id, o);
        }

        let tbl = decode_table_from_info_object(ObjectId(924), ObjectId(923), 0, None, &all_objs)
            .unwrap()
            .unwrap();
        assert!(tbl.is_native_archive());
        assert!(!tbl.repeat_header_rows);
        assert!(tbl.ext.freeze_header_cols);
        assert!(tbl.ext.title_enabled);
        assert!(tbl.ext.title_border_enabled);
        assert!((tbl.ext.title_height_pt - 28.0).abs() < 1e-4);
        assert_eq!(
            tbl.ext
                .title_text_style
                .as_ref()
                .and_then(|s| s.font_size_pt),
            Some(16.0)
        );
        assert_eq!(
            tbl.ext.title_text_style.as_ref().and_then(|s| s.bold),
            Some(true)
        );

        let v0 = tbl.resolved_cell_visual(0, 0);
        assert!(!v0.text_wrap);
        assert_eq!(v0.padding_pt, [6.0, 2.0, 8.0, 3.0]);
        assert!(matches!(
            v0.fill_spec,
            Some(CellFillSpec::LinearGradient { .. })
        ));

        let v1 = tbl.resolved_cell_visual(0, 1);
        assert!(v1.text_wrap);
        assert!(matches!(
            v1.fill_spec,
            Some(CellFillSpec::ImageFill {
                data_id: Some(42),
                technique: 2,
                ..
            })
        ));
        assert!(matches!(
            v1.cell_control.as_ref().map(|c| &c.kind),
            Some(CellControlKind::PopUpMenu(_))
        ));

        let v2 = tbl.resolved_cell_visual(0, 2);
        assert!(v2.has_formula_error_badge);
        assert_eq!(v2.formula_error_message.as_deref(), Some("#DIV/0!"));

        let budget = SecurityBudget::strict_default();
        let d0 = tbl.format_and_evaluate_cell(0, 0, None, &budget).unwrap();
        assert_eq!(d0.override_bg_rgba, Some(0xDCFC_E7FF));
        assert_eq!(d0.override_fg_rgba, Some(0x1665_34FF));
        assert_eq!(d0.override_bold, Some(true));

        let d1 = tbl.format_and_evaluate_cell(0, 1, None, &budget).unwrap();
        assert_eq!(d1.text, "Approved");

        let d2 = tbl.format_and_evaluate_cell(0, 2, None, &budget).unwrap();
        assert!(d2.is_formula_error);
        assert_eq!(d2.error_badge_rgba, Some(COLOR_FORMULA_ERROR_BADGE_RGBA));
        assert_eq!(d2.error_badge_glyph, Some('!'));

        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/samples/native_pages/native_invoice_live_formulas_table.pages");
        if let Ok(bytes) = std::fs::read(&fixture) {
            let mut doc = crate::PagesDocument::open_zip_bytes(&bytes).unwrap();
            let before = doc.tables().unwrap();
            assert!(!before.is_empty());
            assert!(before.iter().all(|t| t.is_native_archive()));
            let _ = doc.evaluate_all_tables(&budget).unwrap();
            let _ = doc.evaluate_all_charts(&budget).unwrap();
            let after = doc.tables().unwrap();
            assert_eq!(before.len(), after.len());
            for (b, a) in before.iter().zip(&after) {
                assert!(a.is_native_archive());
                assert_eq!(b.cells, a.cells);
                assert_eq!(b.ext.typed_values, a.ext.typed_values);
            }
        }
    }

    #[test]
    fn alternating_rows_apply_over_empty_body_cell_fill_with_headers_and_footer() {
        let mut tbl = PagesTable::new(
            ObjectId(9501),
            ObjectId(9502),
            ObjectId(9503),
            ObjectId(9504),
            ObjectId(9505),
            0,
            "BandedTable",
            5,
            3,
        );
        tbl.header_rows = 1;
        tbl.ext.header_cols = 1;
        tbl.ext.footer_rows = 1;
        let mut empty_body_props = RawMessage::default();
        empty_body_props.set_bytes(1, Vec::new());
        let decoded_body = decode_cell_style_properties_message(&empty_body_props);
        assert_eq!(decoded_body.fill_rgba, Some(0));

        tbl.ext.style_network = Some(Box::new(TableStyleNetwork {
            body_cell: Some(decoded_body),
            header_col_cell: Some(CellStyleProperties {
                fill_rgba: Some(0xDCDC_DCFF),
                ..CellStyleProperties::default()
            }),
            table_style: Some(TableStyleProperties {
                alternating_rows_enabled: Some(true),
                alternating_row_fill_rgba: Some(0xF5F5_F5FF),
                ..TableStyleProperties::default()
            }),
            ..TableStyleNetwork::default()
        }));
        tbl.ext.rich_styles.insert(
            (2, 2),
            TableRichCellStyle {
                bg_rgba: Some(0xEEF4_FFFF),
                ..TableRichCellStyle::default()
            },
        );

        let even_body = tbl.resolved_cell_visual(1, 1);
        assert_ne!(even_body.bg_rgba, Some(0xF5F5_F5FF));

        let odd_body = tbl.resolved_cell_visual(2, 1);
        assert_eq!(odd_body.bg_rgba, Some(0xF5F5_F5FF));

        let odd_override = tbl.resolved_cell_visual(2, 2);
        assert_eq!(odd_override.bg_rgba, Some(0xEEF4_FFFF));

        let odd_hdr_col = tbl.resolved_cell_visual(2, 0);
        assert_eq!(odd_hdr_col.bg_rgba, Some(0xDCDC_DCFF));

        let footer_cell = tbl.resolved_cell_visual(4, 1);
        assert_ne!(footer_cell.bg_rgba, Some(0xF5F5_F5FF));
    }
}
