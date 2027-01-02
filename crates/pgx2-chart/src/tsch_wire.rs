#![forbid(unsafe_code)]

//! Pure-Rust, `SecurityBudget`-bounded wire decoder for native `TSCH.*` (`5002`, `5021`, `5022`,
//! `5024`, `5026`, `5028`, `5030`) IWA chart archives and style objects.

use crate::model::{
    AxisConfig, ChartAxisRole, ChartKind, ChartSeries, ChartSpec, ComboSeriesGlyph,
    CurveInterpolation, ErrorBarSpec, LegendPlacement, MarkerSymbol, TrendlineKind,
};
use crate::style_overrides::{
    AxisTickMarkLocation, ChartGradientStop, ChartLinearGradient, ChartReferenceLine,
    ChartStrokeStyle, ChartStyleOverrides, ErrorBarDirection, SecondaryAxisOverride,
    SeriesStyleOverride, TschNumberFormat,
};
use pgx2_contracts::{BudgetViolation, SecurityBudget};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// Native `TSCH.ChartMediatorArchive` message identifier.
pub const MSG_TSCH_CHART_MEDIATOR: u32 = 5000;
/// Native `TSCH.ChartGridArchive` message identifier.
pub const MSG_TSCH_CHART_GRID: u32 = 5002;
/// Native `TSCH.ChartArchive` message identifier.
pub const MSG_TSCH_CHART_ARCHIVE: u32 = 5021;
/// Native `TSCH.ChartStyleArchive` message identifier.
pub const MSG_TSCH_CHART_STYLE: u32 = 5022;
/// Native `TSCH.LegendStyleArchive` message identifier.
pub const MSG_TSCH_LEGEND_STYLE: u32 = 5024;
/// Native `TSCH.ChartAxisStyleArchive` message identifier.
pub const MSG_TSCH_AXIS_STYLE: u32 = 5026;
/// Native `TSCH.ChartSeriesStyleArchive` message identifier.
pub const MSG_TSCH_SERIES_STYLE: u32 = 5028;
/// Native `TSCH.ReferenceLineStyleArchive` message identifier.
pub const MSG_TSCH_REFERENCE_LINE_STYLE: u32 = 5030;
pub(crate) const MSG_TSCH_REFERENCE_LINE_NON_STYLE: u32 = 5031;

const MAX_TSCH_WIRE_DEPTH: usize = 24;
const MAX_TSCH_FIELDS_PER_MSG: usize = 16_384;
const MAX_TSCH_DASH_ELEMENTS: usize = 32;
const MAX_TSCH_STYLE_ENTRIES: usize = 4_096;
const MAX_TSCH_REFERENCE_LINES: usize = 64;
const MAX_TSCH_GRADIENT_STOPS: usize = 32;
const MAX_TSCH_CHART_DIM_PT: f32 = 4_096.0;

/// Structured fail-closed error returned when decoding native `TSCH.*` binary messages.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TschWireError {
    /// A `SecurityBudget` limit was violated.
    Budget(BudgetViolation),
    /// Wire stream ended before a field or length-delimited payload completed.
    UnexpectedEof,
    /// Protobuf varint exceeded 64 bits.
    VarintOverflow,
    /// Encountered an unsupported wire type tag (`6` or `7`).
    InvalidWireType(u8),
    /// Encountered illegal protobuf field number `0`.
    ZeroFieldNumber,
    /// Protobuf submessage or group nesting exceeded safety limit.
    NestingDepthExceeded,
    /// Single protobuf message exceeded field count safety limit.
    FieldCountExceeded,
    /// UTF-8 string field contained invalid byte sequences.
    InvalidUtf8,
    /// Style inheritance graph contained a cycle or exceeded `max_idref_hops`.
    StyleInheritanceCycle {
        /// Object identifier where the cycle or hop limit triggered.
        object_id: u64,
    },
    /// Structural error inside a `TSCH.*` payload.
    MalformedField(&'static str),
}

impl From<BudgetViolation> for TschWireError {
    fn from(v: BudgetViolation) -> Self {
        TschWireError::Budget(v)
    }
}

impl fmt::Display for TschWireError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Budget(v) => write!(f, "TSCH wire budget violation: {}", v),
            Self::UnexpectedEof => write!(f, "unexpected end of TSCH wire payload"),
            Self::VarintOverflow => write!(f, "TSCH protobuf varint overflow"),
            Self::InvalidWireType(wt) => write!(f, "invalid TSCH protobuf wire type {}", wt),
            Self::ZeroFieldNumber => write!(f, "illegal TSCH protobuf field number 0"),
            Self::NestingDepthExceeded => write!(f, "TSCH protobuf nesting depth exceeded"),
            Self::FieldCountExceeded => write!(f, "TSCH protobuf field count exceeded"),
            Self::InvalidUtf8 => write!(f, "invalid UTF-8 string in TSCH wire message"),
            Self::StyleInheritanceCycle { object_id } => {
                write!(
                    f,
                    "TSCH style inheritance cycle or hop cap at object {}",
                    object_id
                )
            }
            Self::MalformedField(name) => write!(f, "malformed TSCH wire field '{}'", name),
        }
    }
}

impl std::error::Error for TschWireError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Budget(v) => Some(v),
            _ => None,
        }
    }
}

/// Decoded header metadata from an embedded `TSS.StyleArchive` (`f1`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TschStyleHeader {
    /// Human-readable style name.
    pub name: String,
    /// Canonical style identifier (for example `"chart-style-1-series_0"`).
    pub style_identifier: String,
    /// Optional parent style object identifier for stylesheet inheritance.
    pub parent_object_id: Option<u64>,
}

/// Decoded `TSCH.ChartStyleArchive` (`5022`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TschChartStyle {
    /// Style header metadata.
    pub header: TschStyleHeader,
    /// Optional outer chart background fill (`0xRRGGBBAA`).
    pub background_fill_rgba: Option<u32>,
    /// Optional plot-area background fill (`0xRRGGBBAA`).
    pub plot_background_fill_rgba: Option<u32>,
    /// Optional chart border stroke.
    pub border_stroke: Option<ChartStrokeStyle>,
    /// Optional font family name.
    pub font_family: Option<String>,
    /// Optional chart title font size in points.
    pub title_font_size_pt: Option<f32>,
    /// Optional chart title color (`0xRRGGBBAA`).
    pub title_color_rgba: Option<u32>,
    /// Optional 100%-stacked flag inferred from style properties.
    pub percent_stacked_100: Option<bool>,
}

/// Decoded `TSCH.LegendStyleArchive` (`5024`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TschLegendStyle {
    /// Style header metadata.
    pub header: TschStyleHeader,
    /// Optional legend placement override.
    pub placement: Option<LegendPlacement>,
    /// Optional legend font family.
    pub font_family: Option<String>,
    /// Optional legend font size in points.
    pub font_size_pt: Option<f32>,
    /// Optional legend fill color (`0xRRGGBBAA`).
    pub fill_rgba: Option<u32>,
    /// Optional legend border stroke.
    pub border_stroke: Option<ChartStrokeStyle>,
}

/// Decoded `TSCH.ChartAxisStyleArchive` (`5026`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct TschAxisStyle {
    /// Style header metadata.
    pub header: TschStyleHeader,
    /// Axis role (`PrimaryY` or `SecondaryY`) inferred from identifier or field.
    pub role: ChartAxisRole,
    /// True when this style describes a category/X axis rather than a value/Y axis.
    pub is_category_axis: bool,
    /// Optional axis title.
    pub title: Option<String>,
    /// Optional axis line stroke.
    pub axis_stroke: Option<ChartStrokeStyle>,
    /// Optional major gridline stroke.
    pub gridline_stroke: Option<ChartStrokeStyle>,
    /// Optional label font size in points.
    pub label_font_size_pt: Option<f32>,
    /// Optional tick label rotation angle in degrees.
    pub tick_label_angle_deg: Option<f32>,
    /// Optional minimum axis override.
    pub min_override: Option<f64>,
    /// Optional maximum axis override.
    pub max_override: Option<f64>,
    /// Optional logarithmic scale flag.
    pub log10_scale: Option<bool>,
    /// Optional major gridline visibility.
    pub show_major_grid: Option<bool>,
    /// Optional minor gridline visibility.
    pub show_minor_grid: Option<bool>,
    /// Optional tick label prefix.
    pub value_prefix: Option<String>,
    /// Optional tick label suffix.
    pub value_suffix: Option<String>,
    /// Optional decimal precision.
    pub decimals: Option<u8>,
}

impl Default for TschAxisStyle {
    fn default() -> Self {
        Self {
            header: TschStyleHeader::default(),
            role: ChartAxisRole::PrimaryY,
            is_category_axis: false,
            title: None,
            axis_stroke: None,
            gridline_stroke: None,
            label_font_size_pt: None,
            tick_label_angle_deg: None,
            min_override: None,
            max_override: None,
            log10_scale: None,
            show_major_grid: None,
            show_minor_grid: None,
            value_prefix: None,
            value_suffix: None,
            decimals: None,
        }
    }
}

/// Decoded `TSCH.ChartSeriesStyleArchive` (`5028`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TschSeriesStyle {
    /// Style header metadata.
    pub header: TschStyleHeader,
    /// Optional series fill color (`0xRRGGBBAA`).
    pub fill_rgba: Option<u32>,
    /// Optional series stroke style.
    pub stroke: Option<ChartStrokeStyle>,
    /// Optional marker symbol.
    pub marker: Option<MarkerSymbol>,
    /// Optional marker radius in points.
    pub marker_size_pt: Option<f32>,
    /// Optional error bar specification.
    pub error_bars: Option<ErrorBarSpec>,
    /// Optional error bar stroke style.
    pub error_bar_stroke: Option<ChartStrokeStyle>,
    /// Optional data-label visibility.
    pub show_data_labels: Option<bool>,
}

/// Decoded `TSCH.ReferenceLineStyleArchive` (`5030`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct TschReferenceLineStyle {
    /// Style header metadata.
    pub header: TschStyleHeader,
    /// Value where the reference line is anchored.
    pub value: f64,
    /// Display label.
    pub label: String,
    /// Stroke styling.
    pub stroke: ChartStrokeStyle,
    /// Target axis role.
    pub axis: ChartAxisRole,
    /// Whether label should be shown.
    pub show_label: bool,
}

/// Object lookup store mapping IWA object IDs to `(message_type, raw_message_bytes)` for style resolution.
#[non_exhaustive]
#[derive(Debug, Clone, Default)]
pub struct TschStyleObjectStore {
    objects: BTreeMap<u64, (u32, Vec<u8>)>,
}

impl TschStyleObjectStore {
    /// Creates an empty style object store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a raw archive object payload by object ID and message type.
    pub fn insert(&mut self, object_id: u64, msg_type: u32, payload: Vec<u8>) {
        self.objects.insert(object_id, (msg_type, payload));
    }

    /// Looks up a raw archive object by identifier.
    pub fn get(&self, object_id: u64) -> Option<(u32, &[u8])> {
        self.objects
            .get(&object_id)
            .map(|(t, b)| (*t, b.as_slice()))
    }

    /// Returns the number of registered objects.
    pub fn len(&self) -> usize {
        self.objects.len()
    }

    /// Returns `true` when no objects are stored.
    pub fn is_empty(&self) -> bool {
        self.objects.is_empty()
    }
}

/// Decoded native `TSCH.ChartArchive` (`5021`) result ready for layout and rendering.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedTschChart {
    /// Decoded `ChartSpec` compatible with `solve_chart_layout`.
    pub spec: ChartSpec,
    /// Decoded additive style overrides resolved from `5022`/`5024`/`5026`/`5028`/`5030`.
    pub overrides: ChartStyleOverrides,
    /// Drawable X origin in points (from `TSD.DrawableArchive` geometry if present).
    pub x_pt: f32,
    /// Drawable Y origin in points (from `TSD.DrawableArchive` geometry if present).
    pub y_pt: f32,
    /// Referenced `5022` chart style object ID, if any.
    pub chart_style_id: Option<u64>,
    /// Referenced `5024` legend style object ID, if any.
    pub legend_style_id: Option<u64>,
    /// Referenced `5026` axis style object IDs.
    pub axis_style_ids: Vec<u64>,
    /// Referenced `5028` series style object IDs.
    pub series_style_ids: Vec<u64>,
    /// Referenced `5030` reference line style object IDs.
    pub reference_line_ids: Vec<u64>,
}

/// Decoded `TSCH.ChartGridArchive` (`5002`) grid values.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DecodedTschGrid {
    /// Category/row labels.
    pub row_names: Vec<String>,
    /// Series/column labels.
    pub column_names: Vec<String>,
    /// Column-major numeric series vectors.
    pub series_values: Vec<Vec<f64>>,
}

#[derive(Debug, Clone)]
enum WireVal<'a> {
    Varint(u64),
    Fixed64([u8; 8]),
    Bytes(&'a [u8]),
    Fixed32([u8; 4]),
}

#[derive(Debug, Clone)]
struct WireMsg<'a> {
    fields: Vec<(u32, WireVal<'a>)>,
}

impl<'a> WireMsg<'a> {
    fn decode(buf: &'a [u8], depth: usize, budget: &SecurityBudget) -> Result<Self, TschWireError> {
        budget.validate()?;
        budget.check_entry_bytes(buf.len())?;
        if depth > MAX_TSCH_WIRE_DEPTH {
            return Err(TschWireError::NestingDepthExceeded);
        }
        let mut pos = 0usize;
        let mut fields = Vec::new();
        while pos < buf.len() {
            if fields.len() >= MAX_TSCH_FIELDS_PER_MSG {
                return Err(TschWireError::FieldCountExceeded);
            }
            let tag = read_varint(buf, &mut pos)?;
            let field_no = (tag >> 3) as u32;
            let wt = (tag & 0x07) as u8;
            if field_no == 0 {
                return Err(TschWireError::ZeroFieldNumber);
            }
            match wt {
                0 => {
                    let v = read_varint(buf, &mut pos)?;
                    fields.push((field_no, WireVal::Varint(v)));
                }
                1 => {
                    let end = pos.checked_add(8).ok_or(TschWireError::UnexpectedEof)?;
                    let slice = buf.get(pos..end).ok_or(TschWireError::UnexpectedEof)?;
                    let mut arr = [0u8; 8];
                    arr.copy_from_slice(slice);
                    pos = end;
                    fields.push((field_no, WireVal::Fixed64(arr)));
                }
                2 => {
                    let len = usize::try_from(read_varint(buf, &mut pos)?)
                        .map_err(|_| TschWireError::VarintOverflow)?;
                    let end = pos.checked_add(len).ok_or(TschWireError::UnexpectedEof)?;
                    let slice = buf.get(pos..end).ok_or(TschWireError::UnexpectedEof)?;
                    pos = end;
                    fields.push((field_no, WireVal::Bytes(slice)));
                }
                3 => {
                    skip_group(buf, &mut pos, field_no, depth + 1)?;
                }
                4 => return Err(TschWireError::MalformedField("unmatched_end_group")),
                5 => {
                    let end = pos.checked_add(4).ok_or(TschWireError::UnexpectedEof)?;
                    let slice = buf.get(pos..end).ok_or(TschWireError::UnexpectedEof)?;
                    let mut arr = [0u8; 4];
                    arr.copy_from_slice(slice);
                    pos = end;
                    fields.push((field_no, WireVal::Fixed32(arr)));
                }
                other => return Err(TschWireError::InvalidWireType(other)),
            }
        }
        Ok(Self { fields })
    }

    fn get_varint(&self, field_no: u32) -> Option<u64> {
        self.fields.iter().rev().find_map(|(n, v)| {
            if *n == field_no {
                if let WireVal::Varint(x) = *v {
                    return Some(x);
                }
            }
            None
        })
    }

    fn get_bool(&self, field_no: u32) -> Option<bool> {
        self.get_varint(field_no).map(|v| v != 0)
    }

    fn get_f32(&self, field_no: u32) -> Option<f32> {
        self.fields.iter().rev().find_map(|(n, v)| {
            if *n == field_no {
                if let WireVal::Fixed32(b) = *v {
                    let val = f32::from_le_bytes(b);
                    if val.is_finite() {
                        return Some(val);
                    }
                }
            }
            None
        })
    }

    fn get_f64(&self, field_no: u32) -> Option<f64> {
        self.fields.iter().rev().find_map(|(n, v)| {
            if *n == field_no {
                match *v {
                    WireVal::Fixed64(b) => {
                        let val = f64::from_le_bytes(b);
                        if val.is_finite() {
                            return Some(val);
                        }
                    }
                    WireVal::Fixed32(b) => {
                        let val = f32::from_le_bytes(b) as f64;
                        if val.is_finite() {
                            return Some(val);
                        }
                    }
                    _ => {}
                }
            }
            None
        })
    }

    fn get_bytes(&self, field_no: u32) -> Option<&'a [u8]> {
        self.fields.iter().rev().find_map(|(n, v)| {
            if *n == field_no {
                if let WireVal::Bytes(b) = *v {
                    return Some(b);
                }
            }
            None
        })
    }

    fn get_all_bytes(&self, field_no: u32) -> Vec<&'a [u8]> {
        self.fields
            .iter()
            .filter_map(|(n, v)| {
                if *n == field_no {
                    if let WireVal::Bytes(b) = *v {
                        return Some(b);
                    }
                }
                None
            })
            .collect()
    }

    fn get_all_f32(&self, field_no: u32) -> Vec<f32> {
        let mut out = Vec::new();
        for (n, v) in &self.fields {
            if *n != field_no {
                continue;
            }
            match v {
                WireVal::Fixed32(b) => {
                    let val = f32::from_le_bytes(*b);
                    if val.is_finite() {
                        out.push(val);
                    }
                }
                WireVal::Bytes(raw) => {
                    for chunk in raw.as_chunks::<4>().0 {
                        if out.len() >= MAX_TSCH_DASH_ELEMENTS {
                            break;
                        }
                        let val = f32::from_le_bytes(*chunk);
                        if val.is_finite() {
                            out.push(val);
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }

    fn get_str(&self, field_no: u32) -> Result<Option<&'a str>, TschWireError> {
        match self.get_bytes(field_no) {
            Some(b) => std::str::from_utf8(b)
                .map(Some)
                .map_err(|_| TschWireError::InvalidUtf8),
            None => Ok(None),
        }
    }
}

fn read_varint(buf: &[u8], pos: &mut usize) -> Result<u64, TschWireError> {
    let mut acc: u64 = 0;
    let mut shift: u32 = 0;
    for i in 0..10 {
        let b = *buf.get(*pos).ok_or(TschWireError::UnexpectedEof)?;
        *pos += 1;
        if i == 9 && b > 1 {
            return Err(TschWireError::VarintOverflow);
        }
        acc |= ((b & 0x7F) as u64) << shift;
        if (b & 0x80) == 0 {
            return Ok(acc);
        }
        shift += 7;
    }
    Err(TschWireError::VarintOverflow)
}

fn skip_group(
    buf: &[u8],
    pos: &mut usize,
    expected_field: u32,
    depth: usize,
) -> Result<(), TschWireError> {
    if depth > MAX_TSCH_WIRE_DEPTH {
        return Err(TschWireError::NestingDepthExceeded);
    }
    let mut seen = 0usize;
    loop {
        seen += 1;
        if seen > MAX_TSCH_FIELDS_PER_MSG {
            return Err(TschWireError::FieldCountExceeded);
        }
        let tag = read_varint(buf, pos)?;
        let field_no = (tag >> 3) as u32;
        let wt = (tag & 0x07) as u8;
        if field_no == 0 {
            return Err(TschWireError::ZeroFieldNumber);
        }
        match wt {
            0 => {
                let _ = read_varint(buf, pos)?;
            }
            1 => {
                let next = pos.checked_add(8).ok_or(TschWireError::UnexpectedEof)?;
                if next > buf.len() {
                    return Err(TschWireError::UnexpectedEof);
                }
                *pos = next;
            }
            2 => {
                let len = usize::try_from(read_varint(buf, pos)?)
                    .map_err(|_| TschWireError::VarintOverflow)?;
                let next = pos.checked_add(len).ok_or(TschWireError::UnexpectedEof)?;
                if next > buf.len() {
                    return Err(TschWireError::UnexpectedEof);
                }
                *pos = next;
            }
            3 => skip_group(buf, pos, field_no, depth + 1)?,
            4 => {
                if field_no != expected_field {
                    return Err(TschWireError::MalformedField("mismatched_end_group"));
                }
                return Ok(());
            }
            5 => {
                let next = pos.checked_add(4).ok_or(TschWireError::UnexpectedEof)?;
                if next > buf.len() {
                    return Err(TschWireError::UnexpectedEof);
                }
                *pos = next;
            }
            other => return Err(TschWireError::InvalidWireType(other)),
        }
    }
}

fn decode_ref_id(
    bytes: &[u8],
    depth: usize,
    budget: &SecurityBudget,
) -> Result<u64, TschWireError> {
    let msg = WireMsg::decode(bytes, depth, budget)?;
    msg.get_varint(1)
        .ok_or(TschWireError::MalformedField("TSP.Reference.identifier"))
}

fn decode_tsp_color_rgba(
    bytes: &[u8],
    depth: usize,
    budget: &SecurityBudget,
) -> Result<Option<u32>, TschWireError> {
    let msg = WireMsg::decode(bytes, depth, budget)?;
    let conv = |f: f32| (f.clamp(0.0, 1.0) * 255.0).round() as u32;
    let model = msg.get_varint(1).unwrap_or(1);
    let a = conv(msg.get_f32(6).unwrap_or(1.0));
    if model == 3 {
        let w = conv(msg.get_f32(11).or_else(|| msg.get_f32(3)).unwrap_or(0.0));
        return Ok(Some((w << 24) | (w << 16) | (w << 8) | a));
    }
    if model == 2 {
        let c = msg.get_f32(7).unwrap_or(0.0).clamp(0.0, 1.0);
        let m = msg.get_f32(8).unwrap_or(0.0).clamp(0.0, 1.0);
        let y = msg.get_f32(9).unwrap_or(0.0).clamp(0.0, 1.0);
        let k = msg.get_f32(10).unwrap_or(0.0).clamp(0.0, 1.0);
        let r = conv((1.0 - c) * (1.0 - k));
        let g = conv((1.0 - m) * (1.0 - k));
        let b = conv((1.0 - y) * (1.0 - k));
        return Ok(Some((r << 24) | (g << 16) | (b << 8) | a));
    }
    if msg.get_f32(3).is_some()
        || msg.get_f32(4).is_some()
        || msg.get_f32(5).is_some()
        || msg.get_f32(6).is_some()
    {
        let r = conv(msg.get_f32(3).unwrap_or(0.0));
        let g = conv(msg.get_f32(4).unwrap_or(0.0));
        let b = conv(msg.get_f32(5).unwrap_or(0.0));
        return Ok(Some((r << 24) | (g << 16) | (b << 8) | a));
    }
    if let Some(packed) = msg.get_varint(2) {
        return Ok(Some(packed as u32));
    }
    Ok(None)
}

fn decode_tsd_fill_with_gradient(
    bytes: &[u8],
    depth: usize,
    budget: &SecurityBudget,
) -> Result<(Option<u32>, Option<ChartLinearGradient>), TschWireError> {
    let fill = WireMsg::decode(bytes, depth, budget)?;
    if let Some(color_bytes) = fill.get_bytes(1) {
        if let Some(rgba) = decode_tsp_color_rgba(color_bytes, depth + 1, budget)? {
            return Ok((Some(rgba), None));
        }
    }
    if let Some(grad_bytes) = fill.get_bytes(2) {
        let grad = WireMsg::decode(grad_bytes, depth + 1, budget)?;
        let opacity = grad.get_f32(3).unwrap_or(1.0).clamp(0.0, 1.0);
        let mut stops = Vec::new();
        for stop_bytes in grad
            .get_all_bytes(2)
            .into_iter()
            .take(MAX_TSCH_GRADIENT_STOPS)
        {
            let stop = WireMsg::decode(stop_bytes, depth + 2, budget)?;
            if let Some(cb) = stop.get_bytes(1) {
                if let Some(rgba) = decode_tsp_color_rgba(cb, depth + 3, budget)? {
                    let fraction = stop.get_f32(2).unwrap_or(0.0).clamp(0.0, 1.0);
                    stops.push(ChartGradientStop {
                        fraction,
                        color_rgba: rgba,
                    });
                }
            }
        }
        stops.sort_by(|a, b| a.fraction.total_cmp(&b.fraction));
        let first_rgba = stops.first().map(|s| s.color_rgba);
        if stops.len() >= 2 {
            let transform_angle = grad.get_bytes(6).and_then(|tb| {
                let tm = WireMsg::decode(tb, depth + 2, budget).ok()?;
                let sp = WireMsg::decode(tm.get_bytes(1)?, depth + 3, budget).ok()?;
                let ep = WireMsg::decode(tm.get_bytes(2)?, depth + 3, budget).ok()?;
                let sx = sp.get_f32(1)?;
                let sy = sp.get_f32(2)?;
                let ex = ep.get_f32(1)?;
                let ey = ep.get_f32(2)?;
                let ang = (ey - sy).atan2(ex - sx).to_degrees();
                if ang.is_finite() {
                    Some(ang)
                } else {
                    None
                }
            });
            let angle_deg = grad
                .get_f32(5)
                .or_else(|| {
                    grad.get_bytes(5)
                        .and_then(|b| WireMsg::decode(b, depth + 2, budget).ok())
                        .and_then(|am| am.get_f32(2).or_else(|| am.get_f32(1)))
                        .map(|rad| -rad.to_degrees())
                })
                .or(transform_angle)
                .filter(|a| a.is_finite())
                .unwrap_or(90.0);
            return Ok((
                first_rgba,
                Some(ChartLinearGradient {
                    angle_deg,
                    opacity,
                    stops,
                }),
            ));
        }
        return Ok((first_rgba, None));
    }
    Ok((decode_tsp_color_rgba(bytes, depth + 1, budget)?, None))
}

fn decode_tsd_fill_rgba(
    bytes: &[u8],
    depth: usize,
    budget: &SecurityBudget,
) -> Result<Option<u32>, TschWireError> {
    decode_tsd_fill_with_gradient(bytes, depth, budget).map(|(c, _)| c)
}

fn decode_charts_nsnumber_double(
    msg: &WireMsg<'_>,
    field_no: u32,
    depth: usize,
    budget: &SecurityBudget,
) -> Result<Option<f64>, TschWireError> {
    if let Some(sub_bytes) = msg.get_bytes(field_no) {
        if !sub_bytes.is_empty() {
            let sub = WireMsg::decode(sub_bytes, depth + 1, budget)?;
            if let Some(v) = sub.get_f64(1) {
                if v.is_finite() {
                    return Ok(Some(v));
                }
            }
        }
    }
    if let Some(v) = msg
        .get_f64(field_no)
        .or_else(|| msg.get_f32(field_no).map(f64::from))
    {
        if v.is_finite() {
            return Ok(Some(v));
        }
    }
    Ok(None)
}

fn decode_charts_double_array(
    bytes: &[u8],
    depth: usize,
    budget: &SecurityBudget,
) -> Result<Vec<f64>, TschWireError> {
    let msg = WireMsg::decode(bytes, depth, budget)?;
    let max_pts = budget.max_chart_data_points().min(MAX_TSCH_STYLE_ENTRIES);
    let mut out = Vec::new();
    for (fn_no, val) in &msg.fields {
        if *fn_no != 1 {
            continue;
        }
        match val {
            WireVal::Fixed64(raw) => {
                if out.len() >= max_pts {
                    return Err(TschWireError::Budget(
                        BudgetViolation::ChartDataPointBudgetExceeded {
                            actual: out.len() + 1,
                            limit: budget.max_chart_data_points(),
                        },
                    ));
                }
                let v = f64::from_le_bytes(*raw);
                out.push(if v.is_finite() { v } else { 0.0 });
            }
            WireVal::Fixed32(raw) => {
                if out.len() >= max_pts {
                    return Err(TschWireError::Budget(
                        BudgetViolation::ChartDataPointBudgetExceeded {
                            actual: out.len() + 1,
                            limit: budget.max_chart_data_points(),
                        },
                    ));
                }
                let v = f32::from_le_bytes(*raw) as f64;
                out.push(if v.is_finite() { v } else { 0.0 });
            }
            WireVal::Bytes(sub_b) => {
                if let Ok(sub) = WireMsg::decode(sub_b, depth + 1, budget) {
                    if let Some(v) = sub.get_f64(1) {
                        if out.len() >= max_pts {
                            return Err(TschWireError::Budget(
                                BudgetViolation::ChartDataPointBudgetExceeded {
                                    actual: out.len() + 1,
                                    limit: budget.max_chart_data_points(),
                                },
                            ));
                        }
                        out.push(if v.is_finite() { v } else { 0.0 });
                        continue;
                    }
                }
                for chunk in sub_b.as_chunks::<8>().0 {
                    if out.len() >= max_pts {
                        return Err(TschWireError::Budget(
                            BudgetViolation::ChartDataPointBudgetExceeded {
                                actual: out.len() + 1,
                                limit: budget.max_chart_data_points(),
                            },
                        ));
                    }
                    let v = f64::from_le_bytes(*chunk);
                    out.push(if v.is_finite() { v } else { 0.0 });
                }
            }
            WireVal::Varint(_) => {}
        }
    }
    Ok(out)
}

fn currency_code_to_prefix(code: &str) -> String {
    match code.trim().to_ascii_uppercase().as_str() {
        "" => "$".to_string(),
        "USD" => "$".to_string(),
        "EUR" => "€".to_string(),
        "GBP" => "£".to_string(),
        "JPY" | "CNY" => "¥".to_string(),
        "KRW" => "₩".to_string(),
        "CHF" => "CHF ".to_string(),
        "CAD" => "CA$".to_string(),
        "AUD" => "A$".to_string(),
        other => format!("{} ", other),
    }
}

fn decode_tsk_number_format(
    bytes: &[u8],
    depth: usize,
    budget: &SecurityBudget,
) -> Result<Option<TschNumberFormat>, TschWireError> {
    if bytes.is_empty() {
        return Ok(None);
    }
    let msg = WireMsg::decode(bytes, depth, budget)?;
    let raw_type = match msg.get_varint(1) {
        Some(t) => t as u32,
        None => return Ok(None),
    };
    let (format_type, prefix, suffix, is_percentage, is_scientific) = match raw_type {
        1 | 256 => (256, String::new(), String::new(), false, false),
        2 | 257 => {
            let code = msg.get_str(3)?.unwrap_or("");
            (
                257,
                currency_code_to_prefix(code),
                String::new(),
                false,
                false,
            )
        }
        3 | 258 => (258, String::new(), "%".to_string(), true, false),
        4 | 259 => (259, String::new(), String::new(), false, true),
        _ => return Ok(None),
    };
    let decimals = msg
        .get_varint(2)
        .filter(|&d| d < 200)
        .map(|d| (d as u8).min(8));
    let negative_parens = matches!(msg.get_varint(4), Some(2 | 3));
    let show_thousands_separator = msg.get_bool(5).unwrap_or(false);
    Ok(Some(TschNumberFormat {
        format_type,
        prefix,
        suffix,
        decimals,
        show_thousands_separator,
        is_percentage,
        is_scientific,
        negative_parens,
    }))
}

fn decode_tsd_stroke(
    bytes: &[u8],
    depth: usize,
    budget: &SecurityBudget,
) -> Result<Option<ChartStrokeStyle>, TschWireError> {
    let msg = WireMsg::decode(bytes, depth, budget)?;
    let width_pt = msg.get_f32(2).unwrap_or(1.0).max(0.0);
    let color_rgba = match msg.get_bytes(1) {
        Some(cb) => decode_tsp_color_rgba(cb, depth + 1, budget)?.unwrap_or(0x3341_55FF),
        None => 0x3341_55FF,
    };
    let mut dash_pattern = Vec::new();
    if let Some(pat_bytes) = msg.get_bytes(6) {
        let pat = WireMsg::decode(pat_bytes, depth + 1, budget)?;
        match pat.get_varint(1) {
            Some(2) => return Ok(None),
            Some(0) => {
                let raw_pat = pat.get_all_f32(4);
                if raw_pat.is_empty() {
                    dash_pattern.push(4.0);
                    dash_pattern.push(2.0);
                } else {
                    for d in raw_pat.into_iter().take(MAX_TSCH_DASH_ELEMENTS) {
                        if d > 0.0 {
                            dash_pattern.push(d);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if width_pt <= 0.0 || (color_rgba & 0xFF) == 0 {
        return Ok(None);
    }
    let opacity = msg.get_f32(7).unwrap_or(1.0).clamp(0.0, 1.0);
    Ok(Some(ChartStrokeStyle {
        color_rgba,
        width_pt,
        dash_pattern,
        opacity,
    }))
}

fn decode_style_header(
    msg: &WireMsg<'_>,
    depth: usize,
    budget: &SecurityBudget,
) -> Result<TschStyleHeader, TschWireError> {
    let Some(super_bytes) = msg.get_bytes(1) else {
        return Ok(TschStyleHeader::default());
    };
    let super_msg = WireMsg::decode(super_bytes, depth + 1, budget)?;
    let name = super_msg.get_str(1)?.unwrap_or("").to_string();
    let style_identifier = super_msg.get_str(2)?.unwrap_or("").to_string();
    let parent_object_id = match super_msg.get_bytes(3) {
        Some(pb) => Some(decode_ref_id(pb, depth + 2, budget)?),
        None => None,
    };
    Ok(TschStyleHeader {
        name,
        style_identifier,
        parent_object_id,
    })
}

fn decode_props_msg<'a>(
    outer: &WireMsg<'a>,
    depth: usize,
    budget: &SecurityBudget,
) -> Result<Option<WireMsg<'a>>, TschWireError> {
    if let Some(p) = outer.get_bytes(10_000).or_else(|| outer.get_bytes(11)) {
        return WireMsg::decode(p, depth + 1, budget).map(Some);
    }
    Ok(None)
}

/// Decodes a native `TSCH.ChartStyleArchive` (`5022`) message.
pub fn decode_chart_style_5022(
    bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<TschChartStyle, TschWireError> {
    let outer = WireMsg::decode(bytes, 1, budget)?;
    let header = decode_style_header(&outer, 1, budget)?;
    let mut out = TschChartStyle {
        header,
        ..TschChartStyle::default()
    };
    if let Some(props) = decode_props_msg(&outer, 1, budget)? {
        if let Some(fb) = props.get_bytes(1) {
            out.background_fill_rgba = decode_tsd_fill_rgba(fb, 3, budget)?;
        }
        if let Some(sb) = props.get_bytes(2) {
            out.border_stroke = decode_tsd_stroke(sb, 3, budget)?;
        }
        if let Some(pfb) = props.get_bytes(3) {
            out.plot_background_fill_rgba = decode_tsd_fill_rgba(pfb, 3, budget)?;
        }
        if let Some(ff) = props.get_str(4)? {
            if !ff.trim().is_empty() {
                out.font_family = Some(ff.to_string());
            }
        }
        if let Some(fs) = props.get_f32(5) {
            if fs > 0.0 {
                out.title_font_size_pt = Some(fs.clamp(6.0, 48.0));
            }
        }
        if let Some(tc) = props.get_bytes(6) {
            out.title_color_rgba = decode_tsp_color_rgba(tc, 3, budget)?;
        }
        if let Some(pct) = props.get_bool(7) {
            out.percent_stacked_100 = Some(pct);
        }
    }
    Ok(out)
}

/// Decodes a native `TSCH.LegendStyleArchive` (`5024`) message.
pub fn decode_legend_style_5024(
    bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<TschLegendStyle, TschWireError> {
    let outer = WireMsg::decode(bytes, 1, budget)?;
    let header = decode_style_header(&outer, 1, budget)?;
    let mut out = TschLegendStyle {
        header,
        ..TschLegendStyle::default()
    };
    if let Some(props) = decode_props_msg(&outer, 1, budget)? {
        if let Some(fb) = props.get_bytes(1) {
            out.fill_rgba = decode_tsd_fill_rgba(fb, 3, budget)?;
        }
        if let Some(sb) = props.get_bytes(2) {
            out.border_stroke = decode_tsd_stroke(sb, 3, budget)?;
        }
        if let Some(ff) = props.get_str(3)? {
            if !ff.trim().is_empty() {
                out.font_family = Some(ff.to_string());
            }
        }
        if let Some(fs) = props.get_f32(4) {
            if fs > 0.0 {
                out.font_size_pt = Some(fs.clamp(5.0, 28.0));
            }
        }
        if let Some(code) = props.get_varint(5) {
            out.placement = Some(LegendPlacement::from_code(code as u32));
        }
    }
    Ok(out)
}

/// Decodes a native `TSCH.ChartAxisStyleArchive` (`5026`) message.
pub fn decode_axis_style_5026(
    bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<TschAxisStyle, TschWireError> {
    let outer = WireMsg::decode(bytes, 1, budget)?;
    let header = decode_style_header(&outer, 1, budget)?;
    let id_lower = header.style_identifier.to_ascii_lowercase();
    let mut is_category_axis = id_lower.contains("categoryaxis")
        || id_lower.contains("cat_axis")
        || id_lower.contains("xaxis");
    let mut role = if id_lower.contains("valueaxis_1")
        || id_lower.contains("secondary")
        || id_lower.contains("rightaxis")
    {
        ChartAxisRole::SecondaryY
    } else {
        ChartAxisRole::PrimaryY
    };

    let mut out = TschAxisStyle {
        header,
        role,
        is_category_axis,
        ..TschAxisStyle::default()
    };
    if let Some(props) = decode_props_msg(&outer, 1, budget)? {
        if let Some(r_code) = props.get_varint(1) {
            role = ChartAxisRole::from_code(r_code as u32);
            out.role = role;
        }
        if let Some(is_cat) = props.get_bool(2) {
            is_category_axis = is_cat;
            out.is_category_axis = is_category_axis;
        }
        if let Some(title) = props.get_str(3)? {
            if !title.is_empty() {
                out.title = Some(title.to_string());
            }
        }
        if let Some(asb) = props.get_bytes(4) {
            out.axis_stroke = decode_tsd_stroke(asb, 3, budget)?;
        }
        if let Some(gsb) = props.get_bytes(5) {
            out.gridline_stroke = decode_tsd_stroke(gsb, 3, budget)?;
        }
        if let Some(fs) = props.get_f32(6) {
            if fs > 0.0 {
                out.label_font_size_pt = Some(fs.clamp(5.0, 28.0));
            }
        }
        if let Some(ang) = props.get_f32(7) {
            out.tick_label_angle_deg = Some(ang.clamp(-90.0, 90.0));
        }
        out.min_override = props.get_f64(8);
        out.max_override = props.get_f64(9);
        out.log10_scale = props.get_bool(10);
        out.show_major_grid = props.get_bool(11);
        out.show_minor_grid = props.get_bool(12);
        if let Some(pfx) = props.get_str(13)? {
            out.value_prefix = Some(pfx.to_string());
        }
        if let Some(sfx) = props.get_str(14)? {
            out.value_suffix = Some(sfx.to_string());
        }
        if let Some(dec) = props.get_varint(15) {
            out.decimals = Some((dec as u8).min(8));
        }
    }
    Ok(out)
}

/// Decodes a native `TSCH.ChartSeriesStyleArchive` (`5028`) message.
pub fn decode_series_style_5028(
    bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<TschSeriesStyle, TschWireError> {
    let outer = WireMsg::decode(bytes, 1, budget)?;
    let header = decode_style_header(&outer, 1, budget)?;
    let mut out = TschSeriesStyle {
        header,
        ..TschSeriesStyle::default()
    };
    if let Some(props) = decode_props_msg(&outer, 1, budget)? {
        if let Some(fb) = props.get_bytes(1) {
            out.fill_rgba = decode_tsd_fill_rgba(fb, 3, budget)?;
        }
        if let Some(sb) = props.get_bytes(2) {
            out.stroke = decode_tsd_stroke(sb, 3, budget)?;
        }
        if let Some(mc) = props.get_varint(3) {
            out.marker = Some(MarkerSymbol::from_code(mc as u32));
        }
        if let Some(ms) = props.get_f32(4) {
            if ms > 0.0 {
                out.marker_size_pt = Some(ms.clamp(1.0, 24.0));
            }
        }
        if let Some(eb_kind) = props.get_varint(5) {
            let eb_val = props.get_f64(6).unwrap_or(0.0);
            out.error_bars = Some(ErrorBarSpec::from_wire_pair(eb_kind as u32, eb_val));
        }
        if let Some(ebs) = props.get_bytes(7) {
            out.error_bar_stroke = decode_tsd_stroke(ebs, 3, budget)?;
        }
        out.show_data_labels = props.get_bool(8);
    }
    Ok(out)
}

/// Decodes a native `TSCH.ReferenceLineStyleArchive` (`5030`) message.
pub fn decode_reference_line_style_5030(
    bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<TschReferenceLineStyle, TschWireError> {
    let outer = WireMsg::decode(bytes, 1, budget)?;
    let header = decode_style_header(&outer, 1, budget)?;
    let mut value = 0.0f64;
    let mut label = String::new();
    let mut stroke = ChartStrokeStyle::dashed(0xDC26_26FF, 1.2, vec![5.0, 3.0]);
    let mut axis = ChartAxisRole::PrimaryY;
    let mut show_label = true;

    if let Some(props) = decode_props_msg(&outer, 1, budget)? {
        if let Some(v) = props.get_f64(1) {
            value = v;
        }
        if let Some(l) = props.get_str(2)? {
            label = l.to_string();
        }
        if let Some(sb) = props.get_bytes(3) {
            if let Some(st) = decode_tsd_stroke(sb, 3, budget)? {
                stroke = st;
            }
        }
        if let Some(ax) = props.get_varint(4) {
            axis = ChartAxisRole::from_code(ax as u32);
        }
        if let Some(sl) = props.get_bool(5) {
            show_label = sl;
        }
    }

    Ok(TschReferenceLineStyle {
        header,
        value,
        label,
        stroke,
        axis,
        show_label,
    })
}

/// Decodes a native `TSCH.ChartGridArchive` (`5002`) payload with strict `SecurityBudget` bounds.
pub fn decode_chart_grid_5002(
    bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<DecodedTschGrid, TschWireError> {
    let msg = WireMsg::decode(bytes, 1, budget)?;
    let mut row_names = Vec::new();
    for rb in msg.get_all_bytes(1) {
        if row_names.len() >= budget.max_chart_data_points() {
            return Err(TschWireError::Budget(
                BudgetViolation::ChartDataPointBudgetExceeded {
                    actual: row_names.len() + 1,
                    limit: budget.max_chart_data_points(),
                },
            ));
        }
        row_names.push(
            std::str::from_utf8(rb)
                .map_err(|_| TschWireError::InvalidUtf8)?
                .to_string(),
        );
    }

    let mut column_names = Vec::new();
    for cb in msg.get_all_bytes(2) {
        if column_names.len() >= MAX_TSCH_STYLE_ENTRIES {
            return Err(TschWireError::Budget(
                BudgetViolation::ChartDataPointBudgetExceeded {
                    actual: column_names.len() + 1,
                    limit: budget.max_chart_data_points(),
                },
            ));
        }
        column_names.push(
            std::str::from_utf8(cb)
                .map_err(|_| TschWireError::InvalidUtf8)?
                .to_string(),
        );
    }

    let grid_rows = msg.get_all_bytes(3);
    let max_series = budget.max_chart_data_points().min(MAX_TSCH_STYLE_ENTRIES);
    let mut series_count = column_names.len();
    if let Some(first_row) = grid_rows.first() {
        let rm = WireMsg::decode(first_row, 2, budget)?;
        series_count = series_count.max(rm.get_all_bytes(1).len());
    }
    if series_count > max_series {
        return Err(TschWireError::Budget(
            BudgetViolation::ChartDataPointBudgetExceeded {
                actual: series_count,
                limit: budget.max_chart_data_points(),
            },
        ));
    }
    let total_points = grid_rows.len().saturating_mul(series_count.max(1));
    budget.check_chart_data_points(total_points)?;

    let mut series_values = vec![Vec::with_capacity(grid_rows.len()); series_count];
    let mut parsed_points = 0usize;
    for row_bytes in grid_rows {
        let rm = WireMsg::decode(row_bytes, 2, budget)?;
        let cells = rm.get_all_bytes(1);
        if cells.len() > max_series {
            return Err(TschWireError::Budget(
                BudgetViolation::ChartDataPointBudgetExceeded {
                    actual: cells.len(),
                    limit: budget.max_chart_data_points(),
                },
            ));
        }
        parsed_points = parsed_points.saturating_add(cells.len());
        budget.check_chart_data_points(parsed_points)?;
        for (ci, cell_bytes) in cells.into_iter().enumerate() {
            if ci >= series_values.len() {
                if series_values.len() >= max_series {
                    return Err(TschWireError::Budget(
                        BudgetViolation::ChartDataPointBudgetExceeded {
                            actual: series_values.len().saturating_add(1),
                            limit: budget.max_chart_data_points(),
                        },
                    ));
                }
                series_values.push(Vec::new());
            }
            let cm = WireMsg::decode(cell_bytes, 3, budget)?;
            let val = cm.get_f64(1).unwrap_or(0.0);
            series_values[ci].push(val);
        }
    }

    Ok(DecodedTschGrid {
        row_names,
        column_names,
        series_values,
    })
}

fn map_native_chart_type(code: u32) -> (ChartKind, bool) {
    match code {
        0 => (ChartKind::ColumnClustered, false),
        1 => (ChartKind::ColumnStacked, false),
        2 => (ChartKind::ColumnPercentStacked, true),
        3 => (ChartKind::BarHorizontal, false),
        4 => (ChartKind::BarStacked, false),
        5 => (ChartKind::BarStacked, true),
        6 => (ChartKind::Line, false),
        7 => (ChartKind::LineArea, false),
        8 => (ChartKind::AreaStacked, false),
        9 => (ChartKind::AreaStacked, true),
        10 => (ChartKind::Pie, false),
        11 => (ChartKind::Donut, false),
        12 => (ChartKind::Scatter, false),
        13 => (ChartKind::Bubble, false),
        14 => (ChartKind::Radar, false),
        15 => (ChartKind::DualAxisCombo, false),
        _ => (ChartKind::ColumnClustered, false),
    }
}

fn resolve_chart_style_chain(
    start_id: u64,
    store: &TschStyleObjectStore,
    budget: &SecurityBudget,
) -> Result<TschChartStyle, TschWireError> {
    let mut chain = Vec::new();
    let mut visited = BTreeSet::new();
    let mut cur = Some(start_id);
    while let Some(oid) = cur {
        if !visited.insert(oid) || chain.len() >= budget.max_idref_hops() {
            return Err(TschWireError::StyleInheritanceCycle { object_id: oid });
        }
        let Some((msg_type, raw)) = store.get(oid) else {
            break;
        };
        if msg_type != MSG_TSCH_CHART_STYLE {
            break;
        }
        let st = decode_chart_style_5022(raw, budget)?;
        cur = st.header.parent_object_id;
        chain.push(st);
    }
    let mut merged = TschChartStyle::default();
    for st in chain.into_iter().rev() {
        merged.header = st.header;
        if st.background_fill_rgba.is_some() {
            merged.background_fill_rgba = st.background_fill_rgba;
        }
        if st.plot_background_fill_rgba.is_some() {
            merged.plot_background_fill_rgba = st.plot_background_fill_rgba;
        }
        if st.border_stroke.is_some() {
            merged.border_stroke = st.border_stroke;
        }
        if st.font_family.is_some() {
            merged.font_family = st.font_family;
        }
        if st.title_font_size_pt.is_some() {
            merged.title_font_size_pt = st.title_font_size_pt;
        }
        if st.title_color_rgba.is_some() {
            merged.title_color_rgba = st.title_color_rgba;
        }
        if st.percent_stacked_100.is_some() {
            merged.percent_stacked_100 = st.percent_stacked_100;
        }
    }
    Ok(merged)
}

fn resolve_series_style_chain(
    start_id: u64,
    store: &TschStyleObjectStore,
    budget: &SecurityBudget,
) -> Result<TschSeriesStyle, TschWireError> {
    let mut chain = Vec::new();
    let mut visited = BTreeSet::new();
    let mut cur = Some(start_id);
    while let Some(oid) = cur {
        if !visited.insert(oid) || chain.len() >= budget.max_idref_hops() {
            return Err(TschWireError::StyleInheritanceCycle { object_id: oid });
        }
        let Some((msg_type, raw)) = store.get(oid) else {
            break;
        };
        if msg_type != MSG_TSCH_SERIES_STYLE {
            break;
        }
        let st = decode_series_style_5028(raw, budget)?;
        cur = st.header.parent_object_id;
        chain.push(st);
    }
    let mut merged = TschSeriesStyle::default();
    for st in chain.into_iter().rev() {
        merged.header = st.header;
        if st.fill_rgba.is_some() {
            merged.fill_rgba = st.fill_rgba;
        }
        if st.stroke.is_some() {
            merged.stroke = st.stroke;
        }
        if st.marker.is_some() {
            merged.marker = st.marker;
        }
        if st.marker_size_pt.is_some() {
            merged.marker_size_pt = st.marker_size_pt;
        }
        if st.error_bars.is_some() {
            merged.error_bars = st.error_bars;
        }
        if st.error_bar_stroke.is_some() {
            merged.error_bar_stroke = st.error_bar_stroke;
        }
        if st.show_data_labels.is_some() {
            merged.show_data_labels = st.show_data_labels;
        }
    }
    Ok(merged)
}

fn resolve_axis_style_chain(
    start_id: u64,
    store: &TschStyleObjectStore,
    budget: &SecurityBudget,
) -> Result<TschAxisStyle, TschWireError> {
    let mut chain = Vec::new();
    let mut visited = BTreeSet::new();
    let mut cur = Some(start_id);
    while let Some(oid) = cur {
        if !visited.insert(oid) || chain.len() >= budget.max_idref_hops() {
            return Err(TschWireError::StyleInheritanceCycle { object_id: oid });
        }
        let Some((msg_type, raw)) = store.get(oid) else {
            break;
        };
        if msg_type != MSG_TSCH_AXIS_STYLE {
            break;
        }
        let st = decode_axis_style_5026(raw, budget)?;
        cur = st.header.parent_object_id;
        chain.push(st);
    }
    let mut merged = TschAxisStyle::default();
    for st in chain.into_iter().rev() {
        merged.header = st.header;
        merged.role = st.role;
        merged.is_category_axis = st.is_category_axis;
        if st.title.is_some() {
            merged.title = st.title;
        }
        if st.axis_stroke.is_some() {
            merged.axis_stroke = st.axis_stroke;
        }
        if st.gridline_stroke.is_some() {
            merged.gridline_stroke = st.gridline_stroke;
        }
        if st.label_font_size_pt.is_some() {
            merged.label_font_size_pt = st.label_font_size_pt;
        }
        if st.tick_label_angle_deg.is_some() {
            merged.tick_label_angle_deg = st.tick_label_angle_deg;
        }
        if st.min_override.is_some() {
            merged.min_override = st.min_override;
        }
        if st.max_override.is_some() {
            merged.max_override = st.max_override;
        }
        if st.log10_scale.is_some() {
            merged.log10_scale = st.log10_scale;
        }
        if st.show_major_grid.is_some() {
            merged.show_major_grid = st.show_major_grid;
        }
        if st.show_minor_grid.is_some() {
            merged.show_minor_grid = st.show_minor_grid;
        }
        if st.value_prefix.is_some() {
            merged.value_prefix = st.value_prefix;
        }
        if st.value_suffix.is_some() {
            merged.value_suffix = st.value_suffix;
        }
        if st.decimals.is_some() {
            merged.decimals = st.decimals;
        }
    }
    Ok(merged)
}

/// Decodes a native `TSCH.ChartArchive` (`5021`) wire message and resolves its style object graph.
pub fn decode_chart_archive_5021(
    bytes: &[u8],
    store: &TschStyleObjectStore,
    budget: &SecurityBudget,
) -> Result<DecodedTschChart, TschWireError> {
    let msg = WireMsg::decode(bytes, 1, budget)?;

    let mut x_pt = 0.0f32;
    let mut y_pt = 0.0f32;
    let mut width_pt = 440.0f32;
    let mut height_pt = 270.0f32;
    if let Some(drawable_bytes) = msg.get_bytes(1) {
        let dr = WireMsg::decode(drawable_bytes, 2, budget)?;
        if let Some(geom_bytes) = dr.get_bytes(1) {
            let gm = WireMsg::decode(geom_bytes, 3, budget)?;
            if let Some(pos_bytes) = gm.get_bytes(1) {
                let pt = WireMsg::decode(pos_bytes, 4, budget)?;
                if let Some(px) = pt.get_f32(1).filter(|v| v.is_finite()) {
                    x_pt = px;
                }
                if let Some(py) = pt.get_f32(2).filter(|v| v.is_finite()) {
                    y_pt = py;
                }
            }
            if let Some(sz_bytes) = gm.get_bytes(2) {
                let sz = WireMsg::decode(sz_bytes, 4, budget)?;
                if let Some(sw) = sz.get_f32(1).filter(|v| v.is_finite() && *v >= 40.0) {
                    width_pt = sw;
                }
                if let Some(sh) = sz.get_f32(2).filter(|v| v.is_finite() && *v >= 40.0) {
                    height_pt = sh;
                }
            }
        }
    }

    let mut chart_type_code = msg.get_varint(2).unwrap_or(0) as u32;
    let (mut kind, mut percent_stacked_100) = map_native_chart_type(chart_type_code);

    let mut title = String::new();
    let mut subtitle = String::new();
    let mut categories = Vec::new();
    let mut series = Vec::new();
    let mut modern_series_colors: Vec<Option<u32>> = Vec::new();
    let mut modern_series_gradients: Vec<Option<ChartLinearGradient>> = Vec::new();
    let mut modern_series_markers: Vec<Option<MarkerSymbol>> = Vec::new();
    let mut modern_series_strokes: Vec<Option<ChartStrokeStyle>> = Vec::new();
    let mut modern_series_eb_strokes: Vec<Option<ChartStrokeStyle>> = Vec::new();
    let mut modern_series_nonstyles: Vec<Option<ModernSeriesNonStyle>> = Vec::new();
    let mut modern_y_title: Option<String> = None;
    let mut modern_sec_y_title: Option<String> = None;
    let mut modern_x_title: Option<String> = None;
    let mut modern_legend_override: Option<LegendPlacement> = None;
    let mut modern_legend_geom: Option<(f32, f32, f32, f32)> = None;
    let mut modern_legend_fill: Option<u32> = None;
    let mut modern_legend_border: Option<ChartStrokeStyle> = None;
    let mut modern_font_family: Option<String> = None;
    let mut modern_title_fs: Option<f32> = None;
    let mut modern_title_col: Option<u32> = None;
    let mut modern_axis_fs: Option<f32> = None;
    let mut modern_legend_fs: Option<f32> = None;
    let mut modern_bg_fill: Option<u32> = None;
    let mut modern_plot_bg_fill: Option<u32> = None;
    let mut modern_interset_gap_pct: Option<f32> = None;
    let mut modern_interbar_gap_pct: Option<f32> = None;
    let mut modern_donut_inner_ratio: Option<f32> = None;
    let mut modern_pie_start_angle_rad = 0.0f32;
    let mut modern_donut_center_title = false;
    let mut modern_radar_start_angle_rad = 0.0f32;
    let mut modern_axis_stroke: Option<ChartStrokeStyle> = None;
    let mut modern_gridline_stroke: Option<ChartStrokeStyle> = None;
    let mut modern_minor_gridline_stroke: Option<ChartStrokeStyle> = None;
    let mut modern_x_tick_angle_deg: Option<f32> = None;
    let mut modern_y_min_override: Option<f64> = None;
    let mut modern_y_max_override: Option<f64> = None;
    let mut modern_y_log10 = false;
    let mut modern_y_num_fmt: Option<TschNumberFormat> = None;
    let mut modern_y_steps: Option<usize> = None;
    let mut modern_sec_y_min_override: Option<f64> = None;
    let mut modern_sec_y_max_override: Option<f64> = None;
    let mut modern_sec_y_log10 = false;
    let mut modern_sec_y_num_fmt: Option<TschNumberFormat> = None;
    let mut modern_show_x_title = true;
    let mut modern_show_y_title = true;
    let mut modern_show_sec_y_title = true;
    let mut modern_show_title = true;
    let mut modern_show_legend = true;
    let mut modern_hide_y_grid = false;
    let mut modern_show_y_minor_grid = false;
    let mut modern_show_x_major_grid: Option<bool> = None;
    let mut modern_show_x_minor_grid: Option<bool> = None;
    let mut modern_show_y_ticks: Option<bool> = None;
    let mut modern_y_tick_loc = AxisTickMarkLocation::None;
    let mut modern_show_sec_y_ticks: Option<bool> = None;
    let mut modern_sec_y_tick_loc = AxisTickMarkLocation::None;
    let mut modern_show_x_ticks: Option<bool> = None;
    let mut modern_x_tick_loc = AxisTickMarkLocation::None;
    let mut modern_show_y_axis_line: Option<bool> = None;
    let mut modern_show_x_axis_line: Option<bool> = None;
    let mut modern_ref_lines: Vec<ChartReferenceLine> = Vec::new();
    let mut modern_is_interactive = false;
    let max_dim_pt = (budget
        .max_image_dimension_px()
        .min(MAX_TSCH_CHART_DIM_PT as u32) as f32)
        .clamp(512.0, MAX_TSCH_CHART_DIM_PT);

    if let Some(m10k_bytes) = msg.get_bytes(10_000) {
        let m10k = WireMsg::decode(m10k_bytes, 2, budget)?;
        if let Some(tc) = m10k.get_varint(1) {
            chart_type_code = tc as u32;
            modern_is_interactive = matches!(chart_type_code, 20 | 21 | 23 | 24);
            (kind, percent_stacked_100) = match chart_type_code {
                1 | 12 | 20 => (ChartKind::ColumnClustered, false),
                2 | 13 | 21 => (ChartKind::BarHorizontal, false),
                3 | 14 => (ChartKind::Line, false),
                4 | 15 => (ChartKind::LineArea, false),
                5 | 16 => (ChartKind::Pie, false),
                6 | 17 => (ChartKind::ColumnStacked, false),
                7 | 18 => (ChartKind::BarStacked, false),
                8 | 19 => (ChartKind::AreaStacked, false),
                9 | 23 => (ChartKind::Scatter, false),
                10 | 11 => (ChartKind::DualAxisCombo, false),
                22 | 24 => (ChartKind::Bubble, false),
                25 | 26 => (ChartKind::Donut, false),
                27 => (ChartKind::Radar, false),
                other => map_native_chart_type(other),
            };
        }
        let series_direction = m10k.get_varint(5).unwrap_or(2);
        if let Some(leg_geom_b) = m10k.get_bytes(3) {
            if let Ok(lg) = WireMsg::decode(leg_geom_b, 3, budget) {
                let lx = lg
                    .get_bytes(1)
                    .and_then(|b| WireMsg::decode(b, 4, budget).ok())
                    .and_then(|p| p.get_f32(1))
                    .unwrap_or(0.0);
                let ly = lg
                    .get_bytes(1)
                    .and_then(|b| WireMsg::decode(b, 4, budget).ok())
                    .and_then(|p| p.get_f32(2))
                    .unwrap_or(0.0);
                let lw = lg
                    .get_bytes(2)
                    .and_then(|b| WireMsg::decode(b, 4, budget).ok())
                    .and_then(|s| s.get_f32(1))
                    .unwrap_or(0.0);
                let lh = lg
                    .get_bytes(2)
                    .and_then(|b| WireMsg::decode(b, 4, budget).ok())
                    .and_then(|s| s.get_f32(2))
                    .unwrap_or(0.0);
                if lx.is_finite() && ly.is_finite() && lw.is_finite() && lh.is_finite() {
                    modern_legend_geom = Some((lx, ly, lw, lh));
                    if lx > width_pt * 0.50 {
                        modern_legend_override = Some(LegendPlacement::Right);
                    } else if lw > 0.0 && (lx + lw) < -width_pt * 0.45 {
                        modern_legend_override = Some(LegendPlacement::Left);
                    } else if ly < -10.0 {
                        modern_legend_override = Some(LegendPlacement::Top);
                    } else {
                        modern_legend_override = Some(LegendPlacement::Bottom);
                    }
                }
            }
        }
        if let Some(grid_b) = m10k.get_bytes(7) {
            let grid = decode_chart_grid_5002(grid_b, budget)?;
            if matches!(kind, ChartKind::Pie | ChartKind::Donut)
                && grid.row_names.len() <= 1
                && grid.series_values.len() > 1
            {
                categories = grid.column_names;
                let vals: Vec<f64> = grid
                    .series_values
                    .iter()
                    .map(|sv| sv.first().copied().unwrap_or(0.0))
                    .collect();
                let ser_name = grid
                    .row_names
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "Series 1".to_string());
                series.push(ChartSeries::new(ser_name, vals));
            } else if series_direction == 1
                && !matches!(kind, ChartKind::Pie | ChartKind::Donut)
                && !grid.row_names.is_empty()
                && !grid.column_names.is_empty()
            {
                categories = grid.column_names;
                for (ri, rname) in grid.row_names.into_iter().enumerate() {
                    let vals: Vec<f64> = grid
                        .series_values
                        .iter()
                        .map(|col_vals| col_vals.get(ri).copied().unwrap_or(0.0))
                        .collect();
                    let name = if rname.is_empty() {
                        format!("Series {}", ri + 1)
                    } else {
                        rname
                    };
                    series.push(ChartSeries::new(name, vals));
                }
            } else {
                categories = grid.row_names;
                for (si, vals) in grid.series_values.into_iter().enumerate() {
                    let name = grid
                        .column_names
                        .get(si)
                        .cloned()
                        .unwrap_or_else(|| format!("Series {}", si + 1));
                    series.push(ChartSeries::new(name, vals));
                }
            }
            if modern_is_interactive {
                if categories.len() > 1 {
                    categories.truncate(1);
                }
                for ser in &mut series {
                    if ser.values.len() > 1 {
                        ser.values.truncate(1);
                    }
                    if ser.x_values.len() > 1 {
                        ser.x_values.truncate(1);
                    }
                    if ser.bubble_sizes.len() > 1 {
                        ser.bubble_sizes.truncate(1);
                    }
                }
            }
        }
        if let Some(cns_ref) = m10k.get_bytes(10) {
            if let Ok(cns_id) = decode_ref_id(cns_ref, 3, budget) {
                if let Some((5023, raw)) = store.get(cns_id) {
                    if let Ok(cns_msg) = WireMsg::decode(raw, 2, budget) {
                        if let Some(p_b) = cns_msg.get_bytes(10_000) {
                            if let Ok(pm) = WireMsg::decode(p_b, 3, budget) {
                                if let Some(ang) = pm.get_f32(19) {
                                    if ang.is_finite() {
                                        modern_pie_start_angle_rad = if ang.abs() > 6.3 {
                                            ang.to_radians()
                                        } else {
                                            ang
                                        };
                                    }
                                }
                                if let Some(show_l) = pm.get_bool(20) {
                                    modern_show_legend = show_l;
                                }
                                if let Some(show_t) = pm.get_bool(21) {
                                    modern_show_title = show_t;
                                }
                                if let Ok(Some(t)) = pm.get_str(23) {
                                    if !t.is_empty() {
                                        title = t.to_string();
                                    }
                                }
                                if let Some(inner_r) = pm.get_f32(27) {
                                    if inner_r.is_finite() && inner_r > 0.05 && inner_r < 0.95 {
                                        modern_donut_inner_ratio = Some(inner_r);
                                    }
                                }
                                if let Some(center_t) = pm.get_bool(28) {
                                    modern_donut_center_title = center_t;
                                }
                                if let Some(r_ang) = pm.get_f32(29) {
                                    if r_ang.is_finite() {
                                        modern_radar_start_angle_rad = if r_ang.abs() > 6.3 {
                                            r_ang.to_radians()
                                        } else {
                                            r_ang
                                        };
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        let mut para_style_table: Vec<(Option<String>, Option<f32>, Option<u32>)> = Vec::new();
        for ps_ref in m10k.get_all_bytes(20) {
            if para_style_table.len() >= MAX_TSCH_STYLE_ENTRIES {
                break;
            }
            let resolved = decode_ref_id(ps_ref, 3, budget)
                .ok()
                .map(|pid| resolve_para_style_typography(pid, store, budget))
                .unwrap_or((None, None, None));
            para_style_table.push(resolved);
        }
        let mut axis_para_candidates: Vec<usize> = Vec::new();
        for (ax_idx, ax_ref) in m10k.get_all_bytes(13).into_iter().enumerate() {
            if let Ok(ax_id) = decode_ref_id(ax_ref, 3, budget) {
                let ax = resolve_modern_axis_style(ax_id, false, store, budget);
                if ax_idx == 0 {
                    axis_para_candidates.extend_from_slice(&ax.para_style_indices);
                }
                if modern_x_tick_angle_deg.is_none() && ax.tick_label_angle_deg.is_some() {
                    modern_x_tick_angle_deg = ax.tick_label_angle_deg;
                }
                if ax_idx == 0 {
                    if ax.show_major_grid == Some(false) || ax.major_grid_stroke_is_none {
                        modern_hide_y_grid = true;
                    } else if modern_gridline_stroke.is_none() && ax.major_grid_stroke.is_some() {
                        modern_gridline_stroke = ax.major_grid_stroke;
                    }
                    if ax.show_minor_grid == Some(true) {
                        modern_show_y_minor_grid = true;
                    }
                    if modern_minor_gridline_stroke.is_none() && ax.minor_grid_stroke.is_some() {
                        modern_minor_gridline_stroke = ax.minor_grid_stroke;
                    }
                    if modern_axis_stroke.is_none() && ax.axis_stroke.is_some() {
                        modern_axis_stroke = ax.axis_stroke;
                    }
                    modern_show_y_ticks = ax.show_major_ticks;
                    modern_y_tick_loc = ax.tick_location;
                    modern_show_y_axis_line = ax.show_axis_line;
                } else if ax_idx == 1 {
                    modern_show_sec_y_ticks = ax.show_major_ticks;
                    modern_sec_y_tick_loc = ax.tick_location;
                }
            }
        }
        for (ax_idx, ax_ref) in m10k.get_all_bytes(14).into_iter().enumerate() {
            if let Ok(ax_id) = decode_ref_id(ax_ref, 3, budget) {
                if let Some((5027, raw)) = store.get(ax_id) {
                    if let Ok(ax_msg) = WireMsg::decode(raw, 2, budget) {
                        if let Some(p_b) = ax_msg.get_bytes(10_000) {
                            if let Ok(pm) = WireMsg::decode(p_b, 3, budget) {
                                let num_fmt = pm
                                    .get_bytes(2)
                                    .or_else(|| pm.get_bytes(42))
                                    .and_then(|fb| decode_tsk_number_format(fb, 4, budget).ok())
                                    .flatten();
                                let max_v = decode_charts_nsnumber_double(&pm, 17, 3, budget)
                                    .ok()
                                    .flatten();
                                let min_v = decode_charts_nsnumber_double(&pm, 18, 3, budget)
                                    .ok()
                                    .flatten();
                                let is_log = pm.get_varint(19) == Some(1);
                                let steps = pm
                                    .get_varint(5)
                                    .filter(|&s| (2..=12).contains(&s))
                                    .map(|s| s as usize);
                                if ax_idx == 0 {
                                    if pm.get_bool(14) == Some(false) {
                                        modern_show_y_title = false;
                                    }
                                    if let Ok(Some(t)) = pm.get_str(16) {
                                        if !t.is_empty() && modern_y_title.is_none() {
                                            modern_y_title = Some(t.to_string());
                                        }
                                    }
                                    if modern_y_max_override.is_none() {
                                        modern_y_max_override = max_v;
                                    }
                                    if modern_y_min_override.is_none() {
                                        modern_y_min_override = min_v;
                                    }
                                    if is_log {
                                        modern_y_log10 = true;
                                    }
                                    if modern_y_num_fmt.is_none() {
                                        modern_y_num_fmt = num_fmt;
                                    }
                                    if modern_y_steps.is_none() {
                                        modern_y_steps = steps;
                                    }
                                } else if ax_idx == 1 {
                                    if pm.get_bool(14) == Some(false) {
                                        modern_show_sec_y_title = false;
                                    }
                                    if let Ok(Some(t)) = pm.get_str(16) {
                                        if !t.is_empty() && modern_sec_y_title.is_none() {
                                            modern_sec_y_title = Some(t.to_string());
                                        }
                                    }
                                    if modern_sec_y_max_override.is_none() {
                                        modern_sec_y_max_override = max_v;
                                    }
                                    if modern_sec_y_min_override.is_none() {
                                        modern_sec_y_min_override = min_v;
                                    }
                                    if is_log {
                                        modern_sec_y_log10 = true;
                                    }
                                    if modern_sec_y_num_fmt.is_none() {
                                        modern_sec_y_num_fmt = num_fmt;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        for ax_ref in m10k.get_all_bytes(15) {
            if let Ok(ax_id) = decode_ref_id(ax_ref, 3, budget) {
                let ax = resolve_modern_axis_style(ax_id, true, store, budget);
                axis_para_candidates.extend_from_slice(&ax.para_style_indices);
                if modern_x_tick_angle_deg.is_none() && ax.tick_label_angle_deg.is_some() {
                    modern_x_tick_angle_deg = ax.tick_label_angle_deg;
                }
                if modern_show_x_major_grid.is_none() {
                    modern_show_x_major_grid = ax.show_major_grid;
                }
                if modern_show_x_minor_grid.is_none() {
                    modern_show_x_minor_grid = ax.show_minor_grid;
                }
                if modern_show_x_ticks.is_none() {
                    modern_show_x_ticks = ax.show_major_ticks;
                    modern_x_tick_loc = ax.tick_location;
                }
                if modern_show_x_axis_line.is_none() {
                    modern_show_x_axis_line = ax.show_axis_line;
                }
                if modern_axis_stroke.is_none() && ax.axis_stroke.is_some() {
                    modern_axis_stroke = ax.axis_stroke;
                }
            }
        }
        for ax_ref in m10k.get_all_bytes(16) {
            if let Ok(ax_id) = decode_ref_id(ax_ref, 3, budget) {
                if let Some((5027, raw)) = store.get(ax_id) {
                    if let Ok(ax_msg) = WireMsg::decode(raw, 2, budget) {
                        if let Some(p_b) = ax_msg.get_bytes(10_000) {
                            if let Ok(pm) = WireMsg::decode(p_b, 3, budget) {
                                if pm.get_bool(13) == Some(false) {
                                    modern_show_x_title = false;
                                }
                                if let Ok(Some(t)) = pm.get_str(15) {
                                    if !t.is_empty() && modern_x_title.is_none() {
                                        modern_x_title = Some(t.to_string());
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        for (idx, tref) in m10k
            .get_all_bytes(17)
            .into_iter()
            .take(MAX_TSCH_STYLE_ENTRIES)
            .enumerate()
        {
            if let Ok(sid) = decode_ref_id(tref, 3, budget) {
                let (col, grad) = resolve_modern_series_fill_and_gradient(sid, kind, store, budget);
                if col.is_some() {
                    if modern_series_colors.len() <= idx {
                        modern_series_colors.resize(idx + 1, None);
                    }
                    modern_series_colors[idx] = col;
                }
                if grad.is_some() {
                    if modern_series_gradients.len() <= idx {
                        modern_series_gradients.resize(idx + 1, None);
                    }
                    modern_series_gradients[idx] = grad;
                }
                let (mk, st, eb_st) =
                    resolve_modern_series_marker_and_stroke(sid, kind, store, budget);
                if mk.is_some() {
                    if modern_series_markers.len() <= idx {
                        modern_series_markers.resize(idx + 1, None);
                    }
                    modern_series_markers[idx] = mk;
                }
                if st.is_some() {
                    if modern_series_strokes.len() <= idx {
                        modern_series_strokes.resize(idx + 1, None);
                    }
                    modern_series_strokes[idx] = st;
                }
                if eb_st.is_some() {
                    if modern_series_eb_strokes.len() <= idx {
                        modern_series_eb_strokes.resize(idx + 1, None);
                    }
                    modern_series_eb_strokes[idx] = eb_st;
                }
            }
        }
        if let Some(f18_b) = m10k.get_bytes(18) {
            if let Ok(f18) = WireMsg::decode(f18_b, 3, budget) {
                for ent_b in f18.get_all_bytes(2) {
                    if let Ok(ent) = WireMsg::decode(ent_b, 4, budget) {
                        let idx = ent.get_varint(1).unwrap_or(0) as usize;
                        if idx >= MAX_TSCH_STYLE_ENTRIES {
                            continue;
                        }
                        if let Some(sref) = ent.get_bytes(2) {
                            if let Ok(sid) = decode_ref_id(sref, 5, budget) {
                                let (col, grad) = resolve_modern_series_fill_and_gradient(
                                    sid, kind, store, budget,
                                );
                                if col.is_some() {
                                    if modern_series_colors.len() <= idx {
                                        modern_series_colors.resize(idx + 1, None);
                                    }
                                    modern_series_colors[idx] = col;
                                    if modern_series_gradients.len() <= idx {
                                        modern_series_gradients.resize(idx + 1, None);
                                    }
                                    modern_series_gradients[idx] = grad;
                                } else if grad.is_some() {
                                    if modern_series_gradients.len() <= idx {
                                        modern_series_gradients.resize(idx + 1, None);
                                    }
                                    modern_series_gradients[idx] = grad;
                                }
                                let (mk, st, eb_st) = resolve_modern_series_marker_and_stroke(
                                    sid, kind, store, budget,
                                );
                                if mk.is_some() {
                                    if modern_series_markers.len() <= idx {
                                        modern_series_markers.resize(idx + 1, None);
                                    }
                                    modern_series_markers[idx] = mk;
                                }
                                if st.is_some() {
                                    if modern_series_strokes.len() <= idx {
                                        modern_series_strokes.resize(idx + 1, None);
                                    }
                                    modern_series_strokes[idx] = st;
                                }
                                if eb_st.is_some() {
                                    if modern_series_eb_strokes.len() <= idx {
                                        modern_series_eb_strokes.resize(idx + 1, None);
                                    }
                                    modern_series_eb_strokes[idx] = eb_st;
                                }
                            }
                        }
                    }
                }
            }
        }
        if let Some(f19_b) = m10k.get_bytes(19) {
            if let Ok(f19) = WireMsg::decode(f19_b, 3, budget) {
                for ent_b in f19.get_all_bytes(2) {
                    if let Ok(ent) = WireMsg::decode(ent_b, 4, budget) {
                        let idx = ent.get_varint(1).unwrap_or(0) as usize;
                        if idx >= MAX_TSCH_STYLE_ENTRIES {
                            continue;
                        }
                        if let Some(sref) = ent.get_bytes(2) {
                            if let Ok(sid) = decode_ref_id(sref, 5, budget) {
                                let sns = resolve_modern_series_nonstyle(
                                    sid,
                                    kind,
                                    chart_type_code,
                                    store,
                                    budget,
                                )?;
                                if modern_series_nonstyles.len() <= idx {
                                    modern_series_nonstyles.resize(idx + 1, None);
                                }
                                modern_series_nonstyles[idx] = Some(sns);
                            }
                        }
                    }
                }
            }
        }
        if let Some(cs_ref) = m10k.get_bytes(9) {
            if let Ok(cs_id) = decode_ref_id(cs_ref, 3, budget) {
                if let Some(st) = resolve_modern_chart_axis_stroke(cs_id, store, budget) {
                    modern_axis_stroke = Some(st);
                }
                if let Some((MSG_TSCH_CHART_STYLE, raw)) = store.get(cs_id) {
                    if let Ok(csm) = WireMsg::decode(raw, 2, budget) {
                        if let Some(pb) = csm.get_bytes(10_000) {
                            if let Ok(pm) = WireMsg::decode(pb, 3, budget) {
                                if let Some(bg_b) = pm.get_bytes(8) {
                                    if !bg_b.is_empty() {
                                        if let Ok(Some(c)) = decode_tsd_fill_rgba(bg_b, 4, budget) {
                                            if (c & 0xFF) > 0 {
                                                modern_bg_fill = Some(c);
                                            }
                                        }
                                    }
                                }
                                if let Some(pbg_b) = pm.get_bytes(14) {
                                    if !pbg_b.is_empty() {
                                        if let Ok(Some(c)) = decode_tsd_fill_rgba(pbg_b, 4, budget)
                                        {
                                            if (c & 0xFF) > 0 {
                                                modern_plot_bg_fill = Some(c);
                                            }
                                        }
                                    }
                                }
                                if let Some(ib) = pm.get_f32(16) {
                                    if ib.is_finite() && (0.0..=500.0).contains(&ib) {
                                        modern_interbar_gap_pct = Some(ib);
                                    }
                                }
                                if let Some(isg) = pm.get_f32(17) {
                                    if isg.is_finite() && (0.0..=500.0).contains(&isg) {
                                        modern_interset_gap_pct = Some(isg);
                                    }
                                }
                                if let Some(tc_b) = pm.get_bytes(19) {
                                    if !tc_b.is_empty() {
                                        if let Ok(Some(c)) = decode_tsp_color_rgba(tc_b, 4, budget)
                                        {
                                            modern_title_col = Some(c);
                                        }
                                    }
                                }
                                if let Some(t_idx) = pm.get_varint(20) {
                                    if let Some((fam, fs, col)) =
                                        para_style_table.get(t_idx as usize)
                                    {
                                        if fam.is_some() && modern_font_family.is_none() {
                                            modern_font_family = fam.clone();
                                        }
                                        if let Some(sz) = *fs {
                                            modern_title_fs = Some(sz);
                                        }
                                        if col.is_some() {
                                            modern_title_col = *col;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if let Some(ls_ref) = m10k.get_bytes(11) {
            if let Ok(ls_id) = decode_ref_id(ls_ref, 3, budget) {
                let (lfill, lstroke, l_pidx) = resolve_modern_legend_style(ls_id, store, budget);
                if let Some(c) = lfill {
                    if (c & 0xFF) > 0 {
                        modern_legend_fill = Some(c);
                    }
                }
                if lstroke.is_some() {
                    modern_legend_border = lstroke;
                }
                if let Some(l_idx) = l_pidx {
                    if let Some((fam, fs, _)) = para_style_table.get(l_idx) {
                        if fam.is_some() && modern_font_family.is_none() {
                            modern_font_family = fam.clone();
                        }
                        if let Some(sz) = *fs {
                            modern_legend_fs = Some(sz);
                        }
                    }
                }
            }
        }
        for p_idx in axis_para_candidates {
            if let Some((fam, fs, _)) = para_style_table.get(p_idx) {
                if fam.is_some() && modern_font_family.is_none() {
                    modern_font_family = fam.clone();
                }
                if modern_axis_fs.is_none() && fs.is_some() {
                    modern_axis_fs = *fs;
                }
            }
        }
        if let Some(f10005_b) = m10k.get_bytes(10_005).or_else(|| msg.get_bytes(10_005)) {
            let mut decoded_rls = decode_modern_reference_lines(
                f10005_b,
                store,
                &series,
                &modern_series_nonstyles,
                budget,
            )?;
            modern_ref_lines.append(&mut decoded_rls);
        }
        let has_modern_secondary = chart_type_code == 11
            && modern_series_nonstyles
                .iter()
                .flatten()
                .any(|sns| sns.axis_role == Some(ChartAxisRole::SecondaryY));
        if matches!(kind, ChartKind::Pie | ChartKind::Donut) {
            if modern_legend_override == Some(LegendPlacement::Right) {
                let extra_right = modern_legend_geom
                    .map(|(lx, _, lw, _)| (lx + lw - width_pt * 0.5 + 16.0).max(188.0))
                    .unwrap_or(188.0);
                width_pt = (width_pt + extra_right).min(max_dim_pt);
            } else if modern_legend_override == Some(LegendPlacement::Left) {
                width_pt = (width_pt + 88.0).min(max_dim_pt);
            }
            height_pt = (height_pt + 44.0).min(max_dim_pt);
        } else {
            let y_left =
                if modern_show_y_title && modern_y_title.is_some() {
                    49.2
                } else {
                    35.2
                } + if modern_show_legend && modern_legend_override == Some(LegendPlacement::Left) {
                    82.0
                } else {
                    0.0
                };
            let top_h =
                if modern_show_title && !title.is_empty() {
                    22.6
                } else {
                    8.6
                } + if modern_show_legend && modern_legend_override == Some(LegendPlacement::Top) {
                    20.0
                } else {
                    0.0
                };
            let leg_h = if modern_show_legend
                && matches!(modern_legend_override, Some(LegendPlacement::Bottom) | None)
            {
                22.0
            } else {
                0.0
            };
            let x_title_h = if modern_show_x_title && modern_x_title.is_some() {
                14.0
            } else {
                0.0
            };
            let default_bottom_h = 25.4 + leg_h + x_title_h;
            let bottom_h = if modern_show_legend
                && matches!(modern_legend_override, Some(LegendPlacement::Bottom) | None)
                && x_title_h == 0.0
            {
                if let Some((_, ly, _, lh)) = modern_legend_geom {
                    if ly.is_finite() && lh.is_finite() && ly > 0.0 && lh > 0.0 {
                        (ly + lh - height_pt * 0.5).clamp(24.0, default_bottom_h)
                    } else {
                        default_bottom_h
                    }
                } else {
                    default_bottom_h
                }
            } else {
                default_bottom_h
            };
            let sec_right = if has_modern_secondary {
                48.0 + if modern_show_sec_y_title && modern_sec_y_title.is_some() {
                    14.0
                } else {
                    0.0
                }
            } else if matches!(
                kind,
                ChartKind::Line | ChartKind::LineArea | ChartKind::AreaStacked
            ) {
                10.0
            } else {
                4.0
            };
            let leg_right =
                if modern_show_legend && modern_legend_override == Some(LegendPlacement::Right) {
                    88.0
                } else {
                    0.0
                };
            width_pt = (width_pt + y_left + sec_right + leg_right).min(max_dim_pt);
            height_pt = (height_pt + top_h + bottom_h).min(max_dim_pt);
        }
    } else if let Some(f10005_b) = msg.get_bytes(10_005) {
        let mut decoded_rls = decode_modern_reference_lines(
            f10005_b,
            store,
            &series,
            &modern_series_nonstyles,
            budget,
        )?;
        modern_ref_lines.append(&mut decoded_rls);
    }

    if let Some(model_bytes) = msg.get_bytes(3) {
        let model = WireMsg::decode(model_bytes, 2, budget)?;
        if let Some(t) = model.get_str(1)? {
            title = t.to_string();
        }
        if let Some(st) = model.get_str(2)? {
            subtitle = st.to_string();
        }

        let grid = if let Some(grid_inline) = model.get_bytes(3) {
            decode_chart_grid_5002(grid_inline, budget)?
        } else if let Some(grid_ref) = model.get_bytes(4) {
            let gid = decode_ref_id(grid_ref, 3, budget)?;
            if let Some((MSG_TSCH_CHART_GRID, raw)) = store.get(gid) {
                decode_chart_grid_5002(raw, budget)?
            } else {
                DecodedTschGrid::default()
            }
        } else {
            DecodedTschGrid::default()
        };

        categories = grid.row_names;
        let axis_roles: Vec<ChartAxisRole> = model
            .get_all_bytes(5)
            .into_iter()
            .filter_map(|b| WireMsg::decode(b, 3, budget).ok())
            .map(|m| ChartAxisRole::from_code(m.get_varint(1).unwrap_or(0) as u32))
            .collect();
        let combo_glyphs: Vec<ComboSeriesGlyph> = model
            .get_all_bytes(5)
            .into_iter()
            .filter_map(|b| WireMsg::decode(b, 3, budget).ok())
            .map(|m| ComboSeriesGlyph::from_code(m.get_varint(2).unwrap_or(0) as u32))
            .collect();

        for (si, vals) in grid.series_values.into_iter().enumerate() {
            let name = grid
                .column_names
                .get(si)
                .cloned()
                .unwrap_or_else(|| format!("Series {}", si + 1));
            let mut ser = ChartSeries::new(name, vals);
            if let Some(&role) = axis_roles.get(si) {
                ser.axis_role = role;
            }
            if let Some(&glyph) = combo_glyphs.get(si) {
                ser.combo_glyph = glyph;
            }
            series.push(ser);
        }
    }

    let mut spec = ChartSpec::new(title, kind, width_pt, height_pt);
    spec.subtitle = subtitle;
    spec.categories = categories;
    spec.series = series;
    if !modern_show_title {
        spec.title.clear();
    }
    if !modern_show_legend {
        spec.legend = LegendPlacement::Hidden;
    } else if let Some(leg) = modern_legend_override {
        spec.legend = leg;
    }
    if modern_show_y_title {
        if let Some(yt) = modern_y_title {
            spec.primary_y_axis.title = yt;
        }
    }
    if modern_show_x_title {
        if let Some(xt) = modern_x_title {
            spec.x_axis.title = xt;
        }
    }
    if let Some(ymin) = modern_y_min_override {
        spec.primary_y_axis.min_override = Some(ymin);
    }
    if let Some(ymax) = modern_y_max_override {
        spec.primary_y_axis.max_override = Some(ymax);
    }
    if modern_y_log10 {
        spec.primary_y_axis.log10_scale = true;
    }
    if modern_show_y_minor_grid {
        spec.primary_y_axis.show_minor_grid = true;
    }
    if let Some(ref fmt) = modern_y_num_fmt {
        apply_tsk_format_to_axis(fmt, &mut spec.primary_y_axis);
    }
    if modern_show_sec_y_title {
        if let Some(ref syt) = modern_sec_y_title {
            spec.secondary_y_axis.title = syt.clone();
        }
    }
    if let Some(smin) = modern_sec_y_min_override {
        spec.secondary_y_axis.min_override = Some(smin);
    }
    if let Some(smax) = modern_sec_y_max_override {
        spec.secondary_y_axis.max_override = Some(smax);
    }
    if modern_sec_y_log10 {
        spec.secondary_y_axis.log10_scale = true;
    }
    if let Some(ref fmt) = modern_sec_y_num_fmt {
        apply_tsk_format_to_axis(fmt, &mut spec.secondary_y_axis);
    }
    if let Some(inner_r) = modern_donut_inner_ratio {
        spec.donut_inner_ratio = inner_r;
    }
    let is_stacked_bar = matches!(
        kind,
        ChartKind::ColumnStacked | ChartKind::ColumnPercentStacked | ChartKind::BarStacked
    );
    if let Some(isg_pct) = modern_interset_gap_pct {
        let bars_per_set = if is_stacked_bar {
            1.0f32
        } else {
            spec.series.len().max(1) as f32
        };
        let ib_frac = if is_stacked_bar {
            0.0
        } else {
            modern_interbar_gap_pct.unwrap_or(0.0) / 100.0
        };
        let isg_frac = (isg_pct / 100.0) * 1.04;
        let denom = bars_per_set + (bars_per_set - 1.0).max(0.0) * ib_frac + isg_frac;
        if denom > 0.1 {
            spec.bar_gap_ratio = (isg_frac / denom).clamp(0.08, 0.70);
        }
    } else if msg.get_bytes(10_000).is_some() {
        spec.bar_gap_ratio = 0.42;
    }
    if modern_hide_y_grid {
        spec.primary_y_axis.show_major_grid = false;
    }
    for (idx, col_opt) in modern_series_colors.iter().enumerate() {
        if let Some(col) = *col_opt {
            if let Some(ser) = spec.series.get_mut(idx) {
                ser.color_override_rgba = Some(col);
            }
        }
    }
    for (idx, mk_opt) in modern_series_markers.iter().enumerate() {
        if let Some(mk) = *mk_opt {
            if let Some(ser) = spec.series.get_mut(idx) {
                ser.marker = mk;
            }
        }
    }
    if msg.get_bytes(10_000).is_some()
        && matches!(kind, ChartKind::AreaStacked | ChartKind::LineArea)
    {
        for (idx, ser) in spec.series.iter_mut().enumerate() {
            let explicit_mk = modern_series_markers.get(idx).and_then(|m| *m);
            if explicit_mk.is_none() {
                ser.marker = MarkerSymbol::None;
            }
        }
    }
    for (idx, sns_opt) in modern_series_nonstyles.iter().enumerate() {
        if let Some(sns) = sns_opt {
            if idx == 0 {
                if let Some(we) = sns.pie_wedge_explosion {
                    if let Some(ser0) = spec.series.first_mut() {
                        ser0.explode_pie_ratio = we;
                    }
                }
            }
            if let Some(ser) = spec.series.get_mut(idx) {
                if let Some(dl) = sns.show_data_labels {
                    ser.show_data_labels = dl;
                }
                if let Some(curve) = sns.curve {
                    ser.curve = curve;
                }
                if let Some(glyph) = sns.combo_glyph {
                    ser.combo_glyph = glyph;
                }
                if let Some(role) = sns.axis_role {
                    ser.axis_role = role;
                }
                if let Some(tr) = sns.trendline {
                    ser.trendline = tr;
                }
                if let Some(eb) = sns.error_bars {
                    ser.error_bars = eb;
                }
            }
        }
    }
    spec.validate_budget(budget)?;

    let mut overrides = ChartStyleOverrides::new();
    if msg.get_bytes(10_000).is_some() {
        overrides.border_stroke = Some(ChartStrokeStyle::solid(0x0000_0000, 0.0));
        if let Some(bg) = modern_bg_fill {
            overrides.background_fill_rgba = Some(bg);
        }
        if let Some(pbg) = modern_plot_bg_fill {
            overrides.plot_background_fill_rgba = Some(pbg);
        }
        if let Some(ast) = modern_axis_stroke {
            overrides.axis_stroke = Some(ast);
        }
        if modern_hide_y_grid {
            overrides.gridline_stroke = Some(ChartStrokeStyle::solid(0x0000_0000, 0.0));
        } else if let Some(gs) = modern_gridline_stroke {
            overrides.gridline_stroke = Some(gs);
        }
        if let Some(mgs) = modern_minor_gridline_stroke {
            overrides.minor_gridline_stroke = Some(mgs);
        }
        if let Some(ang) = modern_x_tick_angle_deg {
            overrides.x_tick_label_angle_deg = ang;
        }
        overrides.legend_geometry_pt = modern_legend_geom;
        overrides.legend_fill_rgba = modern_legend_fill;
        overrides.legend_border_stroke = modern_legend_border;
        overrides.pie_start_angle_rad = modern_pie_start_angle_rad;
        overrides.donut_place_title_at_center = modern_donut_center_title;
        overrides.radar_start_angle_rad = modern_radar_start_angle_rad;
        overrides.show_primary_y_major_ticks = modern_show_y_ticks;
        overrides.primary_y_tick_location = modern_y_tick_loc;
        overrides.show_secondary_y_major_ticks = modern_show_sec_y_ticks;
        overrides.secondary_y_tick_location = modern_sec_y_tick_loc;
        overrides.show_x_major_ticks = modern_show_x_ticks;
        overrides.x_tick_location = modern_x_tick_loc;
        overrides.show_x_major_grid = modern_show_x_major_grid;
        overrides.show_x_minor_grid = modern_show_x_minor_grid;
        overrides.show_primary_y_axis_line = modern_show_y_axis_line;
        overrides.show_x_axis_line = modern_show_x_axis_line;
        overrides.primary_y_number_format = modern_y_num_fmt;
        overrides.secondary_y_number_format = modern_sec_y_num_fmt;
        overrides.primary_y_step_count = modern_y_steps;
        if let Some(fam) = modern_font_family {
            overrides.font_family = Some(fam);
        }
        if let Some(tfs) = modern_title_fs {
            overrides.title_font_size_pt = Some(tfs);
        }
        if let Some(tcol) = modern_title_col {
            overrides.title_color_rgba = Some(tcol);
        }
        if let Some(afs) = modern_axis_fs {
            overrides.axis_label_font_size_pt = Some(afs);
        }
        if let Some(lfs) = modern_legend_fs {
            overrides.legend_font_size_pt = Some(lfs);
        }
        let has_secondary_active = spec
            .series
            .iter()
            .any(|s| s.axis_role == ChartAxisRole::SecondaryY);
        if has_secondary_active {
            overrides.secondary_axis = Some(SecondaryAxisOverride {
                title: if modern_show_sec_y_title {
                    modern_sec_y_title
                } else {
                    None
                },
                min_override: modern_sec_y_min_override,
                max_override: modern_sec_y_max_override,
                value_prefix: if spec.secondary_y_axis.value_prefix.is_empty() {
                    None
                } else {
                    Some(spec.secondary_y_axis.value_prefix.clone())
                },
                value_suffix: if spec.secondary_y_axis.value_suffix.is_empty() {
                    None
                } else {
                    Some(spec.secondary_y_axis.value_suffix.clone())
                },
                decimals: Some(spec.secondary_y_axis.decimals),
                log10_scale: Some(modern_sec_y_log10),
            });
        }
    }
    for rl in modern_ref_lines.into_iter().take(MAX_TSCH_REFERENCE_LINES) {
        overrides.reference_lines.push(rl);
    }
    let modern_series_len = modern_series_colors
        .len()
        .max(modern_series_gradients.len())
        .max(modern_series_markers.len())
        .max(modern_series_strokes.len())
        .max(modern_series_eb_strokes.len())
        .max(modern_series_nonstyles.len());
    for idx in 0..modern_series_len {
        let col_opt = modern_series_colors.get(idx).copied().flatten();
        let grad_opt = modern_series_gradients.get(idx).cloned().flatten();
        let mk_opt = modern_series_markers.get(idx).copied().flatten();
        let st_opt = modern_series_strokes.get(idx).cloned().flatten();
        let eb_st_opt = modern_series_eb_strokes.get(idx).cloned().flatten();
        let sns_opt = modern_series_nonstyles.get(idx).cloned().flatten();
        let has_sns = sns_opt.is_some();
        if col_opt.is_some()
            || grad_opt.is_some()
            || mk_opt.is_some()
            || st_opt.is_some()
            || eb_st_opt.is_some()
            || has_sns
        {
            let sns = sns_opt.unwrap_or_default();
            overrides.series_overrides.push(SeriesStyleOverride {
                series_index: idx,
                fill_rgba: col_opt,
                stroke: st_opt,
                marker: mk_opt,
                marker_size_pt: None,
                marker_fill_rgba: col_opt,
                error_bars: sns.error_bars,
                error_bar_stroke: eb_st_opt,
                show_data_labels: sns.show_data_labels,
                fill_gradient: grad_opt,
                pie_wedge_explosion: sns.pie_wedge_explosion,
                show_callout_line: sns.show_callout_line,
                show_pie_series_name: sns.show_pie_series_name,
                show_pie_value_label: sns.show_pie_value_label,
                value_label_format: sns.value_label_format,
                pie_label_format: sns.pie_label_format,
                trendline_show_equation: sns.trendline_show_equation,
                trendline_show_r2: sns.trendline_show_r2,
                trendline_label: sns.trendline_label,
                error_bar_direction: sns.error_bar_direction,
                custom_error_neg: sns.custom_error_neg,
                custom_error_pos: sns.custom_error_pos,
                error_bar_std_error: sns.error_bar_std_error,
                x_error_bars: sns.x_error_bars,
            });
        }
    }
    let chart_style_id = match msg.get_bytes(4) {
        Some(rb) => Some(decode_ref_id(rb, 2, budget)?),
        None => None,
    };
    let legend_style_id = match msg.get_bytes(5) {
        Some(rb) => Some(decode_ref_id(rb, 2, budget)?),
        None => None,
    };

    let mut axis_style_ids = Vec::new();
    for rb in msg.get_all_bytes(6) {
        if axis_style_ids.len() >= MAX_TSCH_STYLE_ENTRIES {
            return Err(TschWireError::FieldCountExceeded);
        }
        axis_style_ids.push(decode_ref_id(rb, 2, budget)?);
    }
    let mut series_style_ids = Vec::new();
    for rb in msg.get_all_bytes(7) {
        if series_style_ids.len() >= MAX_TSCH_STYLE_ENTRIES {
            return Err(TschWireError::FieldCountExceeded);
        }
        series_style_ids.push(decode_ref_id(rb, 2, budget)?);
    }
    let mut reference_line_ids = Vec::new();
    for rb in msg.get_all_bytes(8) {
        if reference_line_ids.len() >= MAX_TSCH_STYLE_ENTRIES {
            return Err(TschWireError::FieldCountExceeded);
        }
        reference_line_ids.push(decode_ref_id(rb, 2, budget)?);
    }

    if let Some(cs_id) = chart_style_id {
        let cs = resolve_chart_style_chain(cs_id, store, budget)?;
        overrides.background_fill_rgba = cs.background_fill_rgba;
        overrides.plot_background_fill_rgba = cs.plot_background_fill_rgba;
        overrides.border_stroke = cs.border_stroke;
        overrides.font_family = cs.font_family;
        overrides.title_font_size_pt = cs.title_font_size_pt;
        overrides.title_color_rgba = cs.title_color_rgba;
        if let Some(pct) = cs.percent_stacked_100 {
            percent_stacked_100 = pct;
        }
    }
    overrides.percent_stacked_100 = percent_stacked_100;

    if let Some(ls_id) = legend_style_id {
        if let Some((MSG_TSCH_LEGEND_STYLE, raw)) = store.get(ls_id) {
            let ls = decode_legend_style_5024(raw, budget)?;
            if let Some(pl) = ls.placement {
                spec.legend = pl;
            }
            if overrides.font_family.is_none() {
                overrides.font_family = ls.font_family;
            }
            overrides.legend_font_size_pt = ls.font_size_pt;
            if ls.fill_rgba.is_some() {
                overrides.legend_fill_rgba = ls.fill_rgba;
            }
            if ls.border_stroke.is_some() {
                overrides.legend_border_stroke = ls.border_stroke;
            }
        }
    }

    for &ax_id in &axis_style_ids {
        let ax = resolve_axis_style_chain(ax_id, store, budget)?;
        if overrides.axis_stroke.is_none() && ax.axis_stroke.is_some() {
            overrides.axis_stroke = ax.axis_stroke.clone();
        }
        if overrides.gridline_stroke.is_none() && ax.gridline_stroke.is_some() {
            overrides.gridline_stroke = ax.gridline_stroke.clone();
        }
        if overrides.axis_label_font_size_pt.is_none() && ax.label_font_size_pt.is_some() {
            overrides.axis_label_font_size_pt = ax.label_font_size_pt;
        }
        if ax.is_category_axis {
            apply_axis_style_to_config(&ax, &mut spec.x_axis);
            if let Some(ang) = ax.tick_label_angle_deg {
                overrides.x_tick_label_angle_deg = ang;
            }
        } else if ax.role == ChartAxisRole::SecondaryY {
            apply_axis_style_to_config(&ax, &mut spec.secondary_y_axis);
            overrides.secondary_axis = Some(SecondaryAxisOverride {
                title: ax.title,
                min_override: ax.min_override,
                max_override: ax.max_override,
                value_prefix: ax.value_prefix,
                value_suffix: ax.value_suffix,
                decimals: ax.decimals,
                log10_scale: ax.log10_scale,
            });
        } else {
            apply_axis_style_to_config(&ax, &mut spec.primary_y_axis);
        }
    }

    for (idx, &ss_id) in series_style_ids.iter().enumerate() {
        let ss = resolve_series_style_chain(ss_id, store, budget)?;
        if let Some(ser) = spec.series.get_mut(idx) {
            if let Some(col) = ss.fill_rgba {
                ser.color_override_rgba = Some(col);
            }
            if let Some(mk) = ss.marker {
                ser.marker = mk;
            }
            if let Some(eb) = ss.error_bars {
                ser.error_bars = eb;
            }
            if let Some(dl) = ss.show_data_labels {
                ser.show_data_labels = dl;
            }
        }
        overrides.series_overrides.push(SeriesStyleOverride {
            series_index: idx,
            fill_rgba: ss.fill_rgba,
            stroke: ss.stroke,
            marker: ss.marker,
            marker_size_pt: ss.marker_size_pt,
            marker_fill_rgba: ss.fill_rgba,
            error_bars: ss.error_bars,
            error_bar_stroke: ss.error_bar_stroke,
            show_data_labels: ss.show_data_labels,
            ..SeriesStyleOverride::default()
        });
    }

    for &rl_id in &reference_line_ids {
        if let Some((MSG_TSCH_REFERENCE_LINE_STYLE, raw)) = store.get(rl_id) {
            let rl = decode_reference_line_style_5030(raw, budget)?;
            overrides.reference_lines.push(ChartReferenceLine {
                value: rl.value,
                label: rl.label,
                stroke: rl.stroke,
                axis: rl.axis,
                show_label: rl.show_label,
            });
        }
    }

    Ok(DecodedTschChart {
        spec,
        overrides,
        x_pt,
        y_pt,
        chart_style_id,
        legend_style_id,
        axis_style_ids,
        series_style_ids,
        reference_line_ids,
    })
}

fn resolve_para_style_typography(
    start_id: u64,
    store: &TschStyleObjectStore,
    budget: &SecurityBudget,
) -> (Option<String>, Option<f32>, Option<u32>) {
    let mut chain = Vec::new();
    let mut visited = BTreeSet::new();
    let mut cur = Some(start_id);
    while let Some(oid) = cur {
        if !visited.insert(oid) || chain.len() >= budget.max_idref_hops() {
            break;
        }
        let Some((msg_type, raw)) = store.get(oid) else {
            break;
        };
        if msg_type != 2022 {
            break;
        }
        let Ok(m) = WireMsg::decode(raw, 2, budget) else {
            break;
        };
        let parent_id = m
            .get_bytes(1)
            .and_then(|sb| WireMsg::decode(sb, 3, budget).ok())
            .and_then(|sm| sm.get_bytes(3))
            .and_then(|rb| decode_ref_id(rb, 4, budget).ok());
        chain.push(m);
        cur = parent_id;
    }
    let mut family: Option<String> = None;
    let mut font_size: Option<f32> = None;
    let mut color_rgba: Option<u32> = None;
    for m in chain.into_iter().rev() {
        if let Some(cb) = m.get_bytes(11) {
            if let Ok(cp) = WireMsg::decode(cb, 3, budget) {
                if let Ok(Some(f)) = cp.get_str(5) {
                    if !f.trim().is_empty() {
                        family = Some(f.to_string());
                    }
                }
                if let Some(fs) = cp.get_f32(3) {
                    if (5.0..=64.0).contains(&fs) {
                        font_size = Some(fs);
                    }
                }
                if let Some(col_b) = cp.get_bytes(7) {
                    if let Ok(Some(c)) = decode_tsp_color_rgba(col_b, 4, budget) {
                        color_rgba = Some(c);
                    }
                }
            }
        }
    }
    (family, font_size, color_rgba)
}

#[derive(Debug, Clone, Default)]
struct ModernAxisStyleProps {
    axis_stroke: Option<ChartStrokeStyle>,
    major_grid_stroke: Option<ChartStrokeStyle>,
    major_grid_stroke_is_none: bool,
    minor_grid_stroke: Option<ChartStrokeStyle>,
    show_axis_line: Option<bool>,
    show_major_grid: Option<bool>,
    show_minor_grid: Option<bool>,
    show_major_ticks: Option<bool>,
    tick_location: AxisTickMarkLocation,
    para_style_indices: Vec<usize>,
    tick_label_angle_deg: Option<f32>,
}

#[derive(Debug, Clone, Default)]
struct ModernSeriesNonStyle {
    show_data_labels: Option<bool>,
    show_pie_series_name: Option<bool>,
    show_pie_value_label: Option<bool>,
    show_callout_line: Option<bool>,
    value_label_format: Option<TschNumberFormat>,
    pie_label_format: Option<TschNumberFormat>,
    pie_wedge_explosion: Option<f32>,
    curve: Option<CurveInterpolation>,
    combo_glyph: Option<ComboSeriesGlyph>,
    axis_role: Option<ChartAxisRole>,
    trendline: Option<TrendlineKind>,
    trendline_show_equation: Option<bool>,
    trendline_show_r2: Option<bool>,
    trendline_label: Option<String>,
    error_bars: Option<ErrorBarSpec>,
    error_bar_direction: ErrorBarDirection,
    error_bar_std_error: bool,
    custom_error_neg: Vec<f64>,
    custom_error_pos: Vec<f64>,
    x_error_bars: Option<ErrorBarSpec>,
}

fn stroke_pattern_is_none(stroke_bytes: &[u8], depth: usize, budget: &SecurityBudget) -> bool {
    WireMsg::decode(stroke_bytes, depth, budget)
        .ok()
        .and_then(|sm| sm.get_bytes(6))
        .and_then(|pb| WireMsg::decode(pb, depth + 1, budget).ok())
        .and_then(|pat| pat.get_varint(1))
        == Some(2)
}

fn resolve_modern_chart_axis_stroke(
    start_id: u64,
    store: &TschStyleObjectStore,
    budget: &SecurityBudget,
) -> Option<ChartStrokeStyle> {
    let mut chain = Vec::new();
    let mut visited = BTreeSet::new();
    let mut cur = Some(start_id);
    while let Some(oid) = cur {
        if !visited.insert(oid) || chain.len() >= budget.max_idref_hops() {
            break;
        }
        let Some((MSG_TSCH_CHART_STYLE, raw)) = store.get(oid) else {
            break;
        };
        let Ok(m) = WireMsg::decode(raw, 2, budget) else {
            break;
        };
        let parent = decode_style_header(&m, 3, budget)
            .ok()
            .and_then(|h| h.parent_object_id);
        chain.push(m);
        cur = parent;
    }
    let mut stroke: Option<ChartStrokeStyle> = None;
    for m in chain.into_iter().rev() {
        if let Some(pb) = m.get_bytes(10_000) {
            if let Ok(pm) = WireMsg::decode(pb, 3, budget) {
                if let Some(sb) = pm.get_bytes(12) {
                    if sb.is_empty() || stroke_pattern_is_none(sb, 4, budget) {
                        stroke = None;
                    } else if let Ok(Some(st)) = decode_tsd_stroke(sb, 4, budget) {
                        stroke = Some(st);
                    }
                }
            }
        }
    }
    stroke
}

fn resolve_modern_legend_style(
    start_id: u64,
    store: &TschStyleObjectStore,
    budget: &SecurityBudget,
) -> (Option<u32>, Option<ChartStrokeStyle>, Option<usize>) {
    let mut chain = Vec::new();
    let mut visited = BTreeSet::new();
    let mut cur = Some(start_id);
    while let Some(oid) = cur {
        if !visited.insert(oid) || chain.len() >= budget.max_idref_hops() {
            break;
        }
        let Some((MSG_TSCH_LEGEND_STYLE, raw)) = store.get(oid) else {
            break;
        };
        let Ok(m) = WireMsg::decode(raw, 2, budget) else {
            break;
        };
        let parent = decode_style_header(&m, 3, budget)
            .ok()
            .and_then(|h| h.parent_object_id);
        chain.push(m);
        cur = parent;
    }
    let mut fill_rgba: Option<u32> = None;
    let mut border_stroke: Option<ChartStrokeStyle> = None;
    let mut para_idx: Option<usize> = None;
    let mut opacity = 1.0f32;
    for m in chain.into_iter().rev() {
        if let Some(pb) = m.get_bytes(10_000) {
            if let Ok(pm) = WireMsg::decode(pb, 3, budget) {
                if let Some(fb) = pm.get_bytes(1) {
                    if !fb.is_empty() {
                        if let Ok(Some(c)) = decode_tsd_fill_rgba(fb, 4, budget) {
                            fill_rgba = Some(c);
                        }
                    }
                }
                if let Some(l_idx) = pm.get_varint(2) {
                    para_idx = Some(l_idx as usize);
                }
                if let Some(op) = pm.get_f32(3) {
                    if op.is_finite() {
                        opacity = op.clamp(0.0, 1.0);
                    }
                }
                if let Some(sb) = pm.get_bytes(5) {
                    if !sb.is_empty() {
                        if stroke_pattern_is_none(sb, 4, budget) {
                            border_stroke = None;
                        } else if let Ok(Some(st)) = decode_tsd_stroke(sb, 4, budget) {
                            border_stroke = Some(st);
                        }
                    }
                }
            }
        }
    }
    if opacity < 0.999 {
        if let Some(c) = fill_rgba {
            let a = (((c & 0xFF) as f32) * opacity).round() as u32;
            fill_rgba = Some((c & 0xFFFF_FF00) | (a & 0xFF));
        }
        if let Some(ref mut st) = border_stroke {
            st.opacity = (st.opacity * opacity).clamp(0.0, 1.0);
        }
    }
    (fill_rgba, border_stroke, para_idx)
}

fn resolve_modern_axis_style(
    start_id: u64,
    is_category: bool,
    store: &TschStyleObjectStore,
    budget: &SecurityBudget,
) -> ModernAxisStyleProps {
    let mut chain = Vec::new();
    let mut visited = BTreeSet::new();
    let mut cur = Some(start_id);
    while let Some(oid) = cur {
        if !visited.insert(oid) || chain.len() >= budget.max_idref_hops() {
            break;
        }
        let Some((MSG_TSCH_AXIS_STYLE, raw)) = store.get(oid) else {
            break;
        };
        let Ok(m) = WireMsg::decode(raw, 2, budget) else {
            break;
        };
        let parent = decode_style_header(&m, 3, budget)
            .ok()
            .and_then(|h| h.parent_object_id);
        chain.push(m);
        cur = parent;
    }
    let axis_stroke_f = if is_category { 3 } else { 4 };
    let major_grid_f = if is_category { 16 } else { 17 };
    let minor_grid_f = if is_category { 22 } else { 23 };
    let show_axis_f = if is_category { 24 } else { 25 };
    let show_major_grid_f = if is_category { 27 } else { 28 };
    let show_major_ticks_f = if is_category { 29 } else { 30 };
    let show_minor_grid_f = if is_category { 32 } else { 33 };
    let tick_loc_f = if is_category { 36 } else { 37 };

    let mut out = ModernAxisStyleProps::default();
    let mut para_slots: [Option<usize>; 4] = [None; 4];
    for m in chain.into_iter().rev() {
        if let Some(pb) = m.get_bytes(10_000) {
            if let Ok(pm) = WireMsg::decode(pb, 3, budget) {
                if let Some(sb) = pm.get_bytes(axis_stroke_f) {
                    if stroke_pattern_is_none(sb, 4, budget) {
                        out.axis_stroke = None;
                    } else if let Ok(Some(st)) = decode_tsd_stroke(sb, 4, budget) {
                        out.axis_stroke = Some(st);
                    }
                }
                if let Some(gsb) = pm.get_bytes(major_grid_f) {
                    if stroke_pattern_is_none(gsb, 4, budget) {
                        out.major_grid_stroke = None;
                        out.major_grid_stroke_is_none = true;
                    } else if let Ok(Some(st)) = decode_tsd_stroke(gsb, 4, budget) {
                        out.major_grid_stroke = Some(st);
                        out.major_grid_stroke_is_none = false;
                    }
                }
                if let Some(msb) = pm.get_bytes(minor_grid_f) {
                    if stroke_pattern_is_none(msb, 4, budget) {
                        out.minor_grid_stroke = None;
                    } else if let Ok(Some(st)) = decode_tsd_stroke(msb, 4, budget) {
                        out.minor_grid_stroke = Some(st);
                    }
                }
                if let Some(v) = pm.get_bool(show_axis_f) {
                    out.show_axis_line = Some(v);
                }
                if let Some(v) = pm.get_bool(show_major_grid_f) {
                    out.show_major_grid = Some(v);
                }
                if let Some(v) = pm.get_bool(show_minor_grid_f) {
                    out.show_minor_grid = Some(v);
                }
                if let Some(v) = pm.get_bool(show_major_ticks_f) {
                    out.show_major_ticks = Some(v);
                }
                if let Some(code) = pm.get_varint(tick_loc_f) {
                    out.tick_location = AxisTickMarkLocation::from_tsch_code(code);
                }
                for (slot_i, fld) in [7u32, 39, 6, 8].into_iter().enumerate() {
                    if let Some(p_idx) = pm.get_varint(fld) {
                        para_slots[slot_i] = Some(p_idx as usize);
                    }
                }
                for ang_f in [9u32, 10, 11] {
                    if let Some(rad) = pm.get_f32(ang_f) {
                        if rad.is_finite() {
                            if rad.abs() > 1.0e-3 {
                                out.tick_label_angle_deg =
                                    Some(rad.to_degrees().clamp(-90.0, 90.0));
                            } else {
                                out.tick_label_angle_deg = None;
                            }
                            break;
                        }
                    }
                }
            }
        }
    }
    for idx in para_slots.into_iter().flatten() {
        if !out.para_style_indices.contains(&idx) {
            out.para_style_indices.push(idx);
        }
    }
    out
}

fn resolve_modern_series_fill_and_gradient(
    start_id: u64,
    kind: ChartKind,
    store: &TschStyleObjectStore,
    budget: &SecurityBudget,
) -> (Option<u32>, Option<ChartLinearGradient>) {
    let field_order: &[u32] = match kind {
        ChartKind::Pie | ChartKind::Donut => &[17, 14, 13, 12, 11, 15, 16, 165, 6, 7, 8, 9, 10, 1],
        ChartKind::ColumnClustered | ChartKind::ColumnStacked | ChartKind::ColumnPercentStacked => {
            &[13, 14, 12, 11, 15, 16, 17, 165, 6, 7, 8, 9, 10, 1]
        }
        ChartKind::BarHorizontal | ChartKind::BarStacked => {
            &[12, 14, 13, 11, 15, 16, 17, 165, 6, 7, 8, 9, 10, 1]
        }
        ChartKind::LineArea | ChartKind::AreaStacked => {
            &[11, 14, 13, 12, 15, 16, 17, 165, 6, 7, 8, 9, 10, 1]
        }
        ChartKind::Radar => &[165, 14, 13, 12, 11, 17, 15, 16, 6, 7, 8, 9, 10, 1],
        ChartKind::DualAxisCombo => &[16, 15, 13, 14, 12, 11, 17, 165, 6, 7, 8, 9, 10, 1],
        _ => &[14, 13, 12, 11, 17, 15, 16, 165, 6, 7, 8, 9, 10, 1],
    };
    let mut visited = BTreeSet::new();
    let mut cur = Some(start_id);
    while let Some(oid) = cur {
        if !visited.insert(oid) || visited.len() > budget.max_idref_hops() {
            break;
        }
        let Some((MSG_TSCH_SERIES_STYLE, raw)) = store.get(oid) else {
            break;
        };
        let Ok(sm) = WireMsg::decode(raw, 2, budget) else {
            break;
        };
        if let Some(pb) = sm.get_bytes(10_000) {
            if let Ok(pm) = WireMsg::decode(pb, 3, budget) {
                for (fi, &fld) in field_order.iter().enumerate() {
                    if let Some(fb) = pm.get_bytes(fld) {
                        if fb.is_empty() && fi == 0 {
                            return (Some(0x0000_0000), None);
                        }
                        if let Ok((Some(c), grad)) = decode_tsd_fill_with_gradient(fb, 4, budget) {
                            return (Some(c), grad);
                        }
                    }
                }
            }
        }
        cur = decode_style_header(&sm, 3, budget)
            .ok()
            .and_then(|h| h.parent_object_id);
    }
    (None, None)
}

fn map_modern_symbol_type(code: u64) -> MarkerSymbol {
    match code {
        0 => MarkerSymbol::None,
        1 => MarkerSymbol::Circle,
        2 => MarkerSymbol::Diamond,
        3 => MarkerSymbol::TriangleUp,
        4 => MarkerSymbol::Square,
        5 | 6 => MarkerSymbol::Cross,
        _ => MarkerSymbol::Circle,
    }
}

fn resolve_modern_series_marker_and_stroke(
    start_id: u64,
    kind: ChartKind,
    store: &TschStyleObjectStore,
    budget: &SecurityBudget,
) -> (
    Option<MarkerSymbol>,
    Option<ChartStrokeStyle>,
    Option<ChartStrokeStyle>,
) {
    let symbol_fields: &[u32] = match kind {
        ChartKind::Line => &[62, 69],
        ChartKind::LineArea | ChartKind::AreaStacked => &[69, 60],
        ChartKind::DualAxisCombo => &[69, 62, 60],
        ChartKind::Scatter | ChartKind::Bubble => &[69, 62],
        _ => &[],
    };
    let stroke_fields: &[u32] = match kind {
        ChartKind::Line | ChartKind::DualAxisCombo => &[48, 51, 47],
        _ => &[],
    };
    let mut marker: Option<MarkerSymbol> = None;
    let mut stroke: Option<ChartStrokeStyle> = None;
    let mut eb_stroke: Option<ChartStrokeStyle> = None;
    let mut visited = BTreeSet::new();
    let mut cur = Some(start_id);
    while let Some(oid) = cur {
        if !visited.insert(oid) || visited.len() > budget.max_idref_hops() {
            break;
        }
        let Some((MSG_TSCH_SERIES_STYLE, raw)) = store.get(oid) else {
            break;
        };
        let Ok(sm) = WireMsg::decode(raw, 2, budget) else {
            break;
        };
        if let Some(pb) = sm.get_bytes(10_000) {
            if let Ok(pm) = WireMsg::decode(pb, 3, budget) {
                if marker.is_none() {
                    for &fld in symbol_fields {
                        if let Some(code) = pm.get_varint(fld) {
                            marker = Some(map_modern_symbol_type(code));
                            break;
                        }
                    }
                }
                if stroke.is_none() {
                    for &fld in stroke_fields {
                        if let Some(sb) = pm.get_bytes(fld) {
                            if let Ok(Some(st)) = decode_tsd_stroke(sb, 4, budget) {
                                stroke = Some(st);
                                break;
                            }
                        }
                    }
                }
                if eb_stroke.is_none() {
                    for fld in [4u32, 5] {
                        if let Some(sb) = pm.get_bytes(fld) {
                            if let Ok(Some(st)) = decode_tsd_stroke(sb, 4, budget) {
                                eb_stroke = Some(st);
                                break;
                            }
                        }
                    }
                }
            }
        }
        if (symbol_fields.is_empty() || marker.is_some())
            && (stroke_fields.is_empty() || stroke.is_some())
            && eb_stroke.is_some()
        {
            break;
        }
        cur = decode_style_header(&sm, 3, budget)
            .ok()
            .and_then(|h| h.parent_object_id);
    }
    (marker, stroke, eb_stroke)
}

fn resolve_modern_series_nonstyle(
    start_id: u64,
    kind: ChartKind,
    chart_type_code: u32,
    store: &TschStyleObjectStore,
    budget: &SecurityBudget,
) -> Result<ModernSeriesNonStyle, TschWireError> {
    let mut chain = Vec::new();
    let mut visited = BTreeSet::new();
    let mut cur = Some(start_id);
    while let Some(oid) = cur {
        if !visited.insert(oid) || chain.len() >= budget.max_idref_hops() {
            break;
        }
        let Some((5029, raw)) = store.get(oid) else {
            break;
        };
        let Ok(m) = WireMsg::decode(raw, 2, budget) else {
            break;
        };
        let parent = decode_style_header(&m, 3, budget)
            .ok()
            .and_then(|h| h.parent_object_id);
        chain.push(m);
        cur = parent;
    }

    let mut out = ModernSeriesNonStyle::default();
    let mut show_trendline = false;
    let mut trendline_type: u64 = 0;
    let mut trendline_period: usize = 2;
    let mut show_trendline_label = false;
    let mut raw_trendline_label: Option<String> = None;

    let mut show_y_err = false;
    let mut y_err_type: u64 = 0;
    let mut y_err_fixed: f64 = 10.0;
    let mut y_err_pct: f64 = 5.0;
    let mut y_err_stddev: f64 = 1.0;

    let mut show_x_err = false;
    let mut x_err_type: u64 = 0;
    let mut x_err_fixed: f64 = 10.0;
    let mut x_err_pct: f64 = 5.0;
    let mut x_err_stddev: f64 = 1.0;

    for m in chain.into_iter().rev() {
        let Some(pb) = m.get_bytes(10_000) else {
            continue;
        };
        let Ok(pm) = WireMsg::decode(pb, 3, budget) else {
            continue;
        };
        let show_lbl_opt = match kind {
            ChartKind::Pie | ChartKind::Donut => {
                let show_name = pm.get_bool(31).or_else(|| pm.get_bool(43));
                let show_val = pm.get_bool(44);
                if show_name.is_some() {
                    out.show_pie_series_name = show_name;
                }
                if show_val.is_some() {
                    out.show_pie_value_label = show_val;
                }
                match (out.show_pie_series_name, out.show_pie_value_label) {
                    (Some(a), Some(b)) => Some(a || b),
                    (Some(a), None) => Some(a),
                    (None, Some(b)) => Some(b),
                    (None, None) => None,
                }
            }
            ChartKind::Bubble => pm.get_bool(65),
            ChartKind::Scatter => pm.get_bool(67),
            _ => pm.get_bool(39).or_else(|| pm.get_bool(31)),
        };
        if show_lbl_opt.is_some() {
            out.show_data_labels = show_lbl_opt;
        }
        if let Some(cl) = pm.get_bool(45) {
            out.show_callout_line = Some(cl);
        }
        if let Some(fb) = pm.get_bytes(98).or_else(|| pm.get_bytes(21)) {
            if let Ok(Some(fmt)) = decode_tsk_number_format(fb, 4, budget) {
                out.value_label_format = Some(fmt);
            }
        }
        if let Some(fb) = pm
            .get_bytes(99)
            .or_else(|| pm.get_bytes(22))
            .or_else(|| pm.get_bytes(25))
        {
            if let Ok(Some(fmt)) = decode_tsk_number_format(fb, 4, budget) {
                out.pie_label_format = Some(fmt);
            }
        }
        if out.value_label_format.is_none() {
            if let Some(fmt_hint) = pm.get_varint(110) {
                if fmt_hint == 2 {
                    out.value_label_format = Some(TschNumberFormat {
                        format_type: 258,
                        prefix: String::new(),
                        suffix: "%".to_string(),
                        decimals: None,
                        show_thousands_separator: false,
                        is_percentage: true,
                        is_scientific: false,
                        negative_parens: false,
                    });
                }
            }
        }
        if let Some(we) = pm.get_f32(63) {
            if we.is_finite() && we >= 0.0 {
                let norm = if we > 1.0 {
                    (we / 100.0).clamp(0.0, 0.35)
                } else {
                    we.clamp(0.0, 0.35)
                };
                out.pie_wedge_explosion = Some(norm);
            }
        }
        let line_type_code = match kind {
            ChartKind::LineArea | ChartKind::AreaStacked => {
                pm.get_varint(19).or_else(|| pm.get_varint(18))
            }
            _ => pm.get_varint(18),
        };
        if let Some(lt) = line_type_code {
            out.curve = Some(if lt == 2 {
                CurveInterpolation::MonotoneCubicHermite
            } else {
                CurveInterpolation::Linear
            });
        }
        if matches!(chart_type_code, 10 | 11) {
            if let Some(st) = pm.get_varint(26) {
                out.combo_glyph = Some(match st {
                    1 => ComboSeriesGlyph::Area,
                    2 => ComboSeriesGlyph::Line,
                    _ => ComboSeriesGlyph::Bar,
                });
            }
        }
        if chart_type_code == 11 {
            if let Some(ord) = pm.get_varint(64) {
                out.axis_role = Some(if ord == 1 {
                    ChartAxisRole::SecondaryY
                } else {
                    ChartAxisRole::PrimaryY
                });
            }
        } else if chart_type_code == 10 {
            out.axis_role = Some(ChartAxisRole::PrimaryY);
        }

        if let Some(st) = pm.get_bool(37) {
            show_trendline = st;
        }
        if let Some(tt) = pm.get_varint(62) {
            trendline_type = tt;
        }
        if let Some(per) = pm.get_varint(56) {
            trendline_period = (per as usize).clamp(2, 64);
        }
        if let Some(se) = pm.get_bool(59) {
            out.trendline_show_equation = Some(se);
        }
        if let Some(sl) = pm.get_bool(60) {
            show_trendline_label = sl;
        }
        if let Some(sr2) = pm.get_bool(61) {
            out.trendline_show_r2 = Some(sr2);
        }
        if let Ok(Some(lbl)) = pm.get_str(54) {
            if !lbl.is_empty() {
                raw_trendline_label = Some(lbl.to_string());
            }
        }

        if let Some(se) = pm.get_bool(27) {
            show_y_err = se;
        }
        if let Some(et) = pm.get_varint(14) {
            y_err_type = et;
        }
        if let Some(dir) = pm.get_varint(10) {
            out.error_bar_direction = ErrorBarDirection::from_tsch_code(dir);
        }
        if let Some(fv) = pm.get_f64(6).or_else(|| pm.get_f32(6).map(f64::from)) {
            if fv.is_finite() {
                y_err_fixed = fv.abs();
            }
        }
        if let Some(pv) = pm.get_f64(8).or_else(|| pm.get_f32(8).map(f64::from)) {
            if pv.is_finite() {
                y_err_pct = pv.abs();
            }
        }
        if let Some(sv) = pm.get_f64(12).or_else(|| pm.get_f32(12).map(f64::from)) {
            if sv.is_finite() {
                y_err_stddev = sv.abs();
            }
        }
        if let Some(cb) = pm.get_bytes(2) {
            if !cb.is_empty() {
                out.custom_error_neg = decode_charts_double_array(cb, 4, budget)?;
            }
        }
        if let Some(cb) = pm.get_bytes(4) {
            if !cb.is_empty() {
                out.custom_error_pos = decode_charts_double_array(cb, 4, budget)?;
            }
        }

        if let Some(se) = pm.get_bool(28) {
            show_x_err = se;
        }
        if let Some(et) = pm.get_varint(15) {
            x_err_type = et;
        }
        if let Some(fv) = pm.get_f64(7).or_else(|| pm.get_f32(7).map(f64::from)) {
            if fv.is_finite() {
                x_err_fixed = fv.abs();
            }
        }
        if let Some(pv) = pm.get_f64(9).or_else(|| pm.get_f32(9).map(f64::from)) {
            if pv.is_finite() {
                x_err_pct = pv.abs();
            }
        }
        if let Some(sv) = pm.get_f64(13).or_else(|| pm.get_f32(13).map(f64::from)) {
            if sv.is_finite() {
                x_err_stddev = sv.abs();
            }
        }
    }

    if show_trendline {
        out.trendline = Some(match trendline_type {
            1 => TrendlineKind::Logarithmic,
            2 => TrendlineKind::PolynomialDeg2,
            3 => TrendlineKind::Power,
            4 => TrendlineKind::Exponential,
            5 => TrendlineKind::MovingAverage(trendline_period),
            _ => TrendlineKind::LinearOls,
        });
        if show_trendline_label {
            out.trendline_label = raw_trendline_label;
        }
    }
    if show_y_err {
        match y_err_type {
            0 => out.error_bars = Some(ErrorBarSpec::FixedValue(y_err_fixed)),
            1 => out.error_bars = Some(ErrorBarSpec::Percentage(y_err_pct)),
            2 => out.error_bars = Some(ErrorBarSpec::StdDev(y_err_stddev)),
            3 => {
                out.error_bar_std_error = true;
                out.error_bars = Some(ErrorBarSpec::StdDev(1.0));
            }
            4 if !out.custom_error_neg.is_empty() || !out.custom_error_pos.is_empty() => {
                out.error_bars = Some(ErrorBarSpec::FixedValue(0.0));
            }
            _ => {}
        }
    } else {
        out.custom_error_neg.clear();
        out.custom_error_pos.clear();
    }
    if show_x_err {
        out.x_error_bars = match x_err_type {
            0 => Some(ErrorBarSpec::FixedValue(x_err_fixed)),
            1 => Some(ErrorBarSpec::Percentage(x_err_pct)),
            2 => Some(ErrorBarSpec::StdDev(x_err_stddev)),
            _ => None,
        };
    }

    Ok(out)
}

fn decode_5030_stroke(
    oid: u64,
    store: &TschStyleObjectStore,
    budget: &SecurityBudget,
) -> Option<ChartStrokeStyle> {
    let mut visited = BTreeSet::new();
    let mut cur = Some(oid);
    while let Some(id) = cur {
        if !visited.insert(id) || visited.len() > budget.max_idref_hops() {
            break;
        }
        let Some((MSG_TSCH_REFERENCE_LINE_STYLE, raw)) = store.get(id) else {
            break;
        };
        let Ok(m) = WireMsg::decode(raw, 2, budget) else {
            break;
        };
        if let Some(pb) = m.get_bytes(10_000) {
            if let Ok(pm) = WireMsg::decode(pb, 3, budget) {
                if let Some(sb) = pm.get_bytes(1) {
                    if let Ok(Some(st)) = decode_tsd_stroke(sb, 4, budget) {
                        return Some(st);
                    }
                }
            }
        }
        cur = decode_style_header(&m, 3, budget)
            .ok()
            .and_then(|h| h.parent_object_id);
    }
    None
}

fn collect_axis_values(
    series: &[ChartSeries],
    nonstyles: &[Option<ModernSeriesNonStyle>],
    target_axis: ChartAxisRole,
) -> Vec<f64> {
    let mut vals = Vec::new();
    for (idx, ser) in series.iter().enumerate() {
        let role = nonstyles
            .get(idx)
            .and_then(|o| o.as_ref())
            .and_then(|s| s.axis_role)
            .unwrap_or(ser.axis_role);
        if role == target_axis {
            for &v in &ser.values {
                if v.is_finite() {
                    vals.push(v);
                }
            }
        }
    }
    if vals.is_empty() {
        for ser in series {
            for &v in &ser.values {
                if v.is_finite() {
                    vals.push(v);
                }
            }
        }
    }
    vals
}

fn resolve_reference_line_stat(
    rl_type: u64,
    custom_val: Option<f64>,
    vals: &[f64],
) -> Option<(f64, &'static str)> {
    match rl_type {
        0 => custom_val.filter(|v| v.is_finite()).map(|v| (v, "Custom")),
        1 => {
            if vals.is_empty() {
                return None;
            }
            let mean = vals.iter().sum::<f64>() / (vals.len() as f64);
            Some((mean, "Average"))
        }
        2 => vals
            .iter()
            .copied()
            .reduce(f64::max)
            .map(|v| (v, "Maximum")),
        3 => vals
            .iter()
            .copied()
            .reduce(f64::min)
            .map(|v| (v, "Minimum")),
        4 => {
            if vals.is_empty() {
                return None;
            }
            let mut sorted = vals.to_vec();
            sorted.sort_by(|a, b| a.total_cmp(b));
            let mid = sorted.len() / 2;
            let med = if sorted.len().is_multiple_of(2) {
                0.5 * (sorted[mid - 1] + sorted[mid])
            } else {
                sorted[mid]
            };
            Some((med, "Median"))
        }
        _ => custom_val.filter(|v| v.is_finite()).map(|v| (v, "")),
    }
}

fn decode_axis_role_from_axis_id(
    bytes: &[u8],
    depth: usize,
    budget: &SecurityBudget,
) -> ChartAxisRole {
    WireMsg::decode(bytes, depth, budget)
        .ok()
        .and_then(|m| m.get_varint(2))
        .map(|ord| ChartAxisRole::from_code(ord as u32))
        .unwrap_or(ChartAxisRole::PrimaryY)
}

fn decode_modern_reference_lines(
    f10005_bytes: &[u8],
    store: &TschStyleObjectStore,
    series: &[ChartSeries],
    nonstyles: &[Option<ModernSeriesNonStyle>],
    budget: &SecurityBudget,
) -> Result<Vec<ChartReferenceLine>, TschWireError> {
    let container = WireMsg::decode(f10005_bytes, 3, budget)?;
    let theme_stroke = container
        .get_bytes(3)
        .and_then(|rb| decode_ref_id(rb, 4, budget).ok())
        .and_then(|oid| decode_5030_stroke(oid, store, budget));

    let mut style_by_key: BTreeMap<usize, u64> = BTreeMap::new();
    let mut nonstyle_entries: Vec<(usize, ChartAxisRole, Option<u64>, u64)> = Vec::new();

    for f1_b in container.get_all_bytes(1) {
        if nonstyle_entries.len() >= MAX_TSCH_REFERENCE_LINES {
            break;
        }
        if let Ok(m1) = WireMsg::decode(f1_b, 4, budget) {
            let entries = m1.get_all_bytes(2);
            if !entries.is_empty() && m1.get_bytes(3).is_none() {
                for ent_b in entries {
                    if let Ok(ent) = WireMsg::decode(ent_b, 5, budget) {
                        let key = ent.get_varint(1).unwrap_or(0) as usize;
                        if let Some(sref) = ent.get_bytes(2) {
                            if let Ok(oid) = decode_ref_id(sref, 6, budget) {
                                style_by_key.insert(key, oid);
                            }
                        }
                    }
                }
            } else {
                let axis = m1
                    .get_bytes(1)
                    .map(|ab| decode_axis_role_from_axis_id(ab, 5, budget))
                    .unwrap_or(ChartAxisRole::PrimaryY);
                let style_refs = m1.get_all_bytes(2);
                let ns_refs = m1.get_all_bytes(3);
                for (i, nsr) in ns_refs.into_iter().enumerate() {
                    if nonstyle_entries.len() >= MAX_TSCH_REFERENCE_LINES {
                        break;
                    }
                    if let Ok(ns_id) = decode_ref_id(nsr, 5, budget) {
                        let st_id = style_refs
                            .get(i)
                            .and_then(|sr| decode_ref_id(sr, 5, budget).ok());
                        nonstyle_entries.push((i, axis, st_id, ns_id));
                    }
                }
            }
        }
    }

    for f2_b in container.get_all_bytes(2) {
        if nonstyle_entries.len() >= MAX_TSCH_REFERENCE_LINES {
            break;
        }
        if let Ok(m2) = WireMsg::decode(f2_b, 4, budget) {
            let entries = m2.get_all_bytes(2);
            if !entries.is_empty() {
                for ent_b in entries {
                    if nonstyle_entries.len() >= MAX_TSCH_REFERENCE_LINES {
                        break;
                    }
                    if let Ok(ent) = WireMsg::decode(ent_b, 5, budget) {
                        let key = ent.get_varint(1).unwrap_or(0) as usize;
                        if let Some(nsref) = ent.get_bytes(2) {
                            if let Ok(ns_id) = decode_ref_id(nsref, 6, budget) {
                                let st_id = style_by_key.get(&key).copied();
                                nonstyle_entries.push((key, ChartAxisRole::PrimaryY, st_id, ns_id));
                            }
                        }
                    }
                }
            } else if let Some(oid) = m2.get_varint(1) {
                if let Some((MSG_TSCH_REFERENCE_LINE_NON_STYLE, _)) = store.get(oid) {
                    let key = nonstyle_entries.len();
                    let st_id = style_by_key.get(&key).copied();
                    nonstyle_entries.push((key, ChartAxisRole::PrimaryY, st_id, oid));
                }
            }
        }
    }

    let mut out = Vec::new();
    for (_key, default_axis, style_id, ns_id) in
        nonstyle_entries.into_iter().take(MAX_TSCH_REFERENCE_LINES)
    {
        let Some((MSG_TSCH_REFERENCE_LINE_NON_STYLE, raw)) = store.get(ns_id) else {
            continue;
        };
        let ns_msg = WireMsg::decode(raw, 3, budget)?;
        let Some(pb) = ns_msg.get_bytes(10_000).or_else(|| ns_msg.get_bytes(11)) else {
            continue;
        };
        let pm = WireMsg::decode(pb, 4, budget)?;
        if pm.get_bool(5) == Some(false) {
            continue;
        }
        let rl_type = pm.get_varint(1).unwrap_or(0);
        let custom_val = decode_charts_nsnumber_double(&pm, 2, 4, budget)?;
        let custom_label = pm.get_str(3)?.unwrap_or("").trim().to_string();
        let show_label = pm.get_bool(4).unwrap_or(true);
        let show_value_label = pm.get_bool(6).unwrap_or(false);
        let axis = pm
            .get_varint(8)
            .map(|c| ChartAxisRole::from_code(c as u32))
            .unwrap_or(default_axis);

        let vals = collect_axis_values(series, nonstyles, axis);
        let Some((resolved_val, default_name)) =
            resolve_reference_line_stat(rl_type, custom_val, &vals)
        else {
            continue;
        };

        let label = if !show_label && !show_value_label {
            String::new()
        } else if show_label && show_value_label {
            let base = if custom_label.is_empty() {
                default_name.to_string()
            } else {
                custom_label
            };
            if base.is_empty() {
                format!("{:.2}", resolved_val)
            } else {
                format!("{} ({:.2})", base, resolved_val)
            }
        } else if show_label {
            if custom_label.is_empty() {
                default_name.to_string()
            } else {
                custom_label
            }
        } else {
            format!("{:.2}", resolved_val)
        };

        let stroke = style_id
            .and_then(|sid| decode_5030_stroke(sid, store, budget))
            .or_else(|| theme_stroke.clone())
            .unwrap_or_else(|| ChartStrokeStyle::dashed(0xDC26_26FF, 1.2, vec![5.0, 3.0]));

        out.push(ChartReferenceLine {
            value: resolved_val,
            label,
            stroke,
            axis,
            show_label: show_label || show_value_label,
        });
    }
    Ok(out)
}

fn apply_tsk_format_to_axis(fmt: &TschNumberFormat, cfg: &mut AxisConfig) {
    if !fmt.prefix.is_empty() {
        cfg.value_prefix = fmt.prefix.clone();
    }
    if !fmt.suffix.is_empty() {
        cfg.value_suffix = fmt.suffix.clone();
    }
    if let Some(d) = fmt.decimals {
        cfg.decimals = d;
    }
}

fn apply_axis_style_to_config(style: &TschAxisStyle, cfg: &mut AxisConfig) {
    if let Some(ref t) = style.title {
        cfg.title = t.clone();
    }
    if style.min_override.is_some() {
        cfg.min_override = style.min_override;
    }
    if style.max_override.is_some() {
        cfg.max_override = style.max_override;
    }
    if let Some(log) = style.log10_scale {
        cfg.log10_scale = log;
    }
    if let Some(sm) = style.show_major_grid {
        cfg.show_major_grid = sm;
    }
    if let Some(sn) = style.show_minor_grid {
        cfg.show_minor_grid = sn;
    }
    if let Some(ref p) = style.value_prefix {
        cfg.value_prefix = p.clone();
    }
    if let Some(ref s) = style.value_suffix {
        cfg.value_suffix = s.clone();
    }
    if let Some(d) = style.decimals {
        cfg.decimals = d;
    }
}
