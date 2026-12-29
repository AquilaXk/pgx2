#![forbid(unsafe_code)]

use crate::{ModelError, ShapeAnchor, MSG_DRAWABLE_ATTACHMENT};
use pgx2_chart::{
    tsch_wire::{
        decode_chart_archive_5021, TschStyleObjectStore, TschWireError, MSG_TSCH_AXIS_STYLE,
        MSG_TSCH_CHART_GRID, MSG_TSCH_CHART_STYLE, MSG_TSCH_LEGEND_STYLE,
        MSG_TSCH_REFERENCE_LINE_STYLE, MSG_TSCH_SERIES_STYLE,
    },
    AxisConfig, ChartAxisRole, ChartKind, ChartPalette, ChartSeries, ChartSpec,
    ChartStyleOverrides, ComboSeriesGlyph, CurveInterpolation, ErrorBarSpec, LegendPlacement,
    MarkerSymbol, SheetCellSpan, TrendlineKind,
};
use pgx2_contracts::SecurityBudget;
use pgx2_equation::{
    compile_latex_equation, compile_mathml_equation, parse_mathml_equation, typeset_math_node,
    EquationError, TypesetEquation,
};
use pgx2_wire::{decode_reference, encode_reference, ArchiveObject, ObjectId, RawMessage};
use std::collections::{BTreeMap, BTreeSet};

pub const MSG_CHART_MEDIATOR: u32 = 5000;
pub const MSG_CHART_GRID: u32 = 5002;
pub const MSG_CHART_PRESET_MODEL: u32 = 5020;
pub const MSG_CHART_ARCHIVE: u32 = 5021;
pub const MSG_CHART_ARCHIVE_LEGACY: u32 = 10_821;

pub const MSG_EQUATION_ARCHIVE: u32 = 2015;
pub const MSG_EQUATION_IMAGE_ARCHIVE: u32 = 3005;
pub const MSG_EQUATION_ARCHIVE_LEGACY: u32 = 10_822;
pub const EXT_EQUATION_SOURCE: u32 = 100;
pub const EXT_EQUATION_DESCENT: u32 = 101;
pub const EXT_EQUATION_MATHML: u32 = 102;
pub const EXT_EQUATION_METRICS: u32 = 103;

#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct PagesChart {
    pub chart_id: ObjectId,
    pub anchor: ShapeAnchor,
    pub x_pt: f32,
    pub y_pt: f32,
    pub z_order: u32,
    pub spec: ChartSpec,
}

impl PagesChart {
    pub fn new(
        chart_id: ObjectId,
        anchor: ShapeAnchor,
        x_pt: f32,
        y_pt: f32,
        z_order: u32,
        spec: ChartSpec,
    ) -> Self {
        Self {
            chart_id,
            anchor,
            x_pt,
            y_pt,
            z_order,
            spec,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct PagesEquation {
    pub equation_id: ObjectId,
    pub anchor: ShapeAnchor,
    pub x_pt: f32,
    pub y_pt: f32,
    pub latex_source: String,
    pub mathml: String,
    pub display_mode: bool,
    pub font_size_pt: f32,
    pub color_rgba: u32,
    pub width_pt: f32,
    pub ascent_pt: f32,
    pub descent_pt: f32,
    pub baseline_shift_pt: f32,
}

impl PagesEquation {
    pub fn from_latex(
        equation_id: ObjectId,
        anchor: ShapeAnchor,
        latex: &str,
        display_mode: bool,
        font_size_pt: f32,
        color_rgba: u32,
        budget: &SecurityBudget,
    ) -> Result<Self, EquationError> {
        budget.validate()?;
        let bundle = compile_latex_equation(latex, font_size_pt, display_mode, color_rgba, budget)?;
        Ok(Self {
            equation_id,
            anchor,
            x_pt: 0.0,
            y_pt: 0.0,
            latex_source: bundle.latex_source,
            mathml: bundle.mathml,
            display_mode: bundle.typeset.display_mode,
            font_size_pt: bundle.typeset.base_font_size_pt,
            color_rgba,
            width_pt: bundle.typeset.width_pt,
            ascent_pt: bundle.typeset.ascent_pt,
            descent_pt: bundle.typeset.descent_pt,
            baseline_shift_pt: bundle.typeset.baseline_shift_pt,
        })
    }

    pub fn from_mathml(
        equation_id: ObjectId,
        anchor: ShapeAnchor,
        mathml_xml: &str,
        font_size_pt: f32,
        color_rgba: u32,
        budget: &SecurityBudget,
    ) -> Result<Self, EquationError> {
        budget.validate()?;
        let bundle = compile_mathml_equation(mathml_xml, font_size_pt, color_rgba, budget)?;
        Ok(Self {
            equation_id,
            anchor,
            x_pt: 0.0,
            y_pt: 0.0,
            latex_source: bundle.latex_source,
            mathml: bundle.mathml,
            display_mode: bundle.typeset.display_mode,
            font_size_pt: bundle.typeset.base_font_size_pt,
            color_rgba,
            width_pt: bundle.typeset.width_pt,
            ascent_pt: bundle.typeset.ascent_pt,
            descent_pt: bundle.typeset.descent_pt,
            baseline_shift_pt: bundle.typeset.baseline_shift_pt,
        })
    }

    pub fn typeset(&self, budget: &SecurityBudget) -> Result<TypesetEquation, EquationError> {
        budget.validate()?;
        let compile_at = |fs_pt: f32| -> Result<TypesetEquation, EquationError> {
            if !self.latex_source.trim().is_empty() {
                Ok(compile_latex_equation(
                    &self.latex_source,
                    fs_pt,
                    self.display_mode,
                    self.color_rgba,
                    budget,
                )?
                .typeset)
            } else {
                let (ast, tex_opt, parsed_disp) = parse_mathml_equation(&self.mathml, budget)?;
                let eff_disp = self.display_mode || parsed_disp;
                if let Some(ref tex) = tex_opt {
                    if !tex.trim().is_empty() {
                        return Ok(compile_latex_equation(
                            tex,
                            fs_pt,
                            eff_disp,
                            self.color_rgba,
                            budget,
                        )?
                        .typeset);
                    }
                }
                Ok(typeset_math_node(&ast, fs_pt, eff_disp, self.color_rgba))
            }
        };
        let t0 = compile_at(self.font_size_pt)?;
        let target_h = self.ascent_pt + self.descent_pt;
        let is_tall_display_frac = self.display_mode && target_h > 30.0 && self.descent_pt > 14.0;
        let mut res = if is_tall_display_frac {
            let eff_fs = (self.font_size_pt * 0.84).clamp(7.0, 22.0);
            compile_at(eff_fs)?
        } else if self.display_mode && target_h > 18.0 && t0.total_height_pt > 4.0 {
            let eff_target_w = self.width_pt * 1.22;
            let eff_target_h = target_h * 1.22;
            let h_scale = eff_target_h / t0.total_height_pt;
            let w_scale = if eff_target_w > 8.0 && t0.width_pt > 4.0 {
                eff_target_w / t0.width_pt
            } else {
                h_scale
            };
            let scale = w_scale.min(h_scale * 1.25).clamp(1.0, 1.68);
            if scale > 1.03 {
                let scaled_fs = (self.font_size_pt * scale).clamp(8.0, 28.0);
                compile_at(scaled_fs)?
            } else {
                t0
            }
        } else if !self.display_mode && target_h > 10.0 && t0.total_height_pt > 4.0 {
            let h_scale = (target_h / t0.total_height_pt).clamp(1.0, 1.32);
            let w_scale = if self.width_pt > 8.0 && t0.width_pt > 4.0 {
                (self.width_pt / t0.width_pt).clamp(1.0, 1.32)
            } else {
                h_scale
            };
            let scale = w_scale.min(h_scale * 1.22).clamp(1.0, 1.32);
            if scale > 1.04 {
                let scaled_fs = (self.font_size_pt * scale).clamp(7.5, 24.0);
                compile_at(scaled_fs)?
            } else {
                t0
            }
        } else {
            t0
        };
        if self.display_mode
            && !is_tall_display_frac
            && target_h > 18.0
            && res.total_height_pt > target_h
        {
            let dy = 0.5 * (target_h - res.total_height_pt);
            for p in &mut res.primitives {
                match p {
                    pgx2_equation::EquationPrimitive::GlyphRun { y_baseline_pt, .. } => {
                        *y_baseline_pt += dy;
                    }
                    pgx2_equation::EquationPrimitive::RuleLine { y_pt, .. } => {
                        *y_pt += dy;
                    }
                    pgx2_equation::EquationPrimitive::VectorPath { y_offset_pt, .. } => {
                        *y_offset_pt += dy;
                    }
                }
            }
            res.baseline_y_pt += dy;
            res.math_axis_y_pt += dy;
            res.ascent_pt = self.ascent_pt;
            res.descent_pt = self.descent_pt;
            res.baseline_shift_pt = -self.descent_pt;
            res.total_height_pt = target_h;
        } else if !self.display_mode && target_h > 12.0 {
            let min_asc = self.ascent_pt * 1.24;
            let min_desc = self.descent_pt * 1.80;
            if min_asc > res.ascent_pt {
                let dy = min_asc - res.ascent_pt;
                for p in &mut res.primitives {
                    match p {
                        pgx2_equation::EquationPrimitive::GlyphRun { y_baseline_pt, .. } => {
                            *y_baseline_pt += dy;
                        }
                        pgx2_equation::EquationPrimitive::RuleLine { y_pt, .. } => {
                            *y_pt += dy;
                        }
                        pgx2_equation::EquationPrimitive::VectorPath { y_offset_pt, .. } => {
                            *y_offset_pt += dy;
                        }
                    }
                }
                res.ascent_pt = min_asc;
                res.baseline_y_pt += dy;
                res.math_axis_y_pt += dy;
            }
            if min_desc > res.descent_pt {
                res.descent_pt = min_desc;
                res.baseline_shift_pt = -min_desc;
            }
            res.total_height_pt = res.ascent_pt + res.descent_pt;
        }
        Ok(res)
    }
}

fn encode_axis_msg(ax: &AxisConfig) -> RawMessage {
    let mut m = RawMessage::default();
    if !ax.title.is_empty() {
        m.set_str(1, &ax.title);
    }
    if let Some(lo) = ax.min_override {
        m.set_f64(2, lo);
    }
    if let Some(hi) = ax.max_override {
        m.set_f64(3, hi);
    }
    m.set_bool(4, ax.log10_scale);
    m.set_bool(5, ax.show_major_grid);
    m.set_bool(6, ax.show_minor_grid);
    if !ax.value_prefix.is_empty() {
        m.set_str(7, &ax.value_prefix);
    }
    if !ax.value_suffix.is_empty() {
        m.set_str(8, &ax.value_suffix);
    }
    m.set_varint(9, ax.decimals as u64);
    m
}

fn decode_axis_msg(m: &RawMessage) -> Result<AxisConfig, ModelError> {
    Ok(AxisConfig {
        title: m.get_str(1)?.unwrap_or("").to_string(),
        min_override: m.get_f64(2),
        max_override: m.get_f64(3),
        log10_scale: m.get_bool(4).unwrap_or(false),
        show_major_grid: m.get_bool(5).unwrap_or(true),
        show_minor_grid: m.get_bool(6).unwrap_or(false),
        value_prefix: m.get_str(7)?.unwrap_or("").to_string(),
        value_suffix: m.get_str(8)?.unwrap_or("").to_string(),
        decimals: m.get_varint(9).unwrap_or(0) as u8,
    })
}

fn pack_f64_vec_le(vals: &[f64]) -> Vec<u8> {
    let mut out = Vec::with_capacity(vals.len() * 8);
    for &v in vals {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

fn unpack_f64_vec_le(bytes: &[u8]) -> Vec<f64> {
    let mut out = Vec::with_capacity(bytes.len() / 8);
    for ch in bytes.as_chunks::<8>().0 {
        let mut arr = [0u8; 8];
        arr.copy_from_slice(ch);
        out.push(f64::from_le_bytes(arr));
    }
    out
}

fn encode_chart_grid_5002(grid_id: ObjectId, spec: &ChartSpec) -> ArchiveObject {
    let mut gm = RawMessage::default();
    let row_names: Vec<Vec<u8>> = spec
        .categories
        .iter()
        .map(|s| s.as_bytes().to_vec())
        .collect();
    if !row_names.is_empty() {
        gm.replace_repeated_bytes(1, row_names);
    }
    let col_names: Vec<Vec<u8>> = spec
        .series
        .iter()
        .map(|s| s.name.as_bytes().to_vec())
        .collect();
    if !col_names.is_empty() {
        gm.replace_repeated_bytes(2, col_names);
    }
    let max_rows = spec
        .series
        .iter()
        .map(|s| s.values.len())
        .max()
        .unwrap_or(spec.categories.len());
    let mut grid_rows = Vec::with_capacity(max_rows);
    for r in 0..max_rows {
        let mut row_msg = RawMessage::default();
        let mut cell_blobs = Vec::with_capacity(spec.series.len());
        for ser in &spec.series {
            let mut cell = RawMessage::default();
            if let Some(&v) = ser.values.get(r) {
                cell.set_f64(1, v);
            }
            cell_blobs.push(cell.encode());
        }
        if !cell_blobs.is_empty() {
            row_msg.replace_repeated_bytes(1, cell_blobs);
        }
        grid_rows.push(row_msg.encode());
    }
    if !grid_rows.is_empty() {
        gm.replace_repeated_bytes(3, grid_rows);
    }
    ArchiveObject::new_single(grid_id, MSG_CHART_GRID, vec![1, 0, 6], gm)
}

fn decode_chart_grid_5002(grid_msg: &RawMessage) -> (Vec<String>, Vec<ChartSeries>) {
    let mut categories = Vec::new();
    for rb in grid_msg.get_all_bytes(1) {
        categories.push(String::from_utf8_lossy(rb).into_owned());
    }
    let mut col_names = Vec::new();
    for cb in grid_msg.get_all_bytes(2) {
        col_names.push(String::from_utf8_lossy(cb).into_owned());
    }
    let grid_rows = grid_msg.get_all_bytes(3);
    let series_count = col_names.len().max(
        grid_rows
            .first()
            .and_then(|r| RawMessage::decode(r).ok())
            .map(|rm| rm.get_all_bytes(1).len())
            .unwrap_or(0),
    );
    let mut series_vals: Vec<Vec<f64>> = vec![Vec::new(); series_count];
    for rb in grid_rows {
        if let Ok(rm) = RawMessage::decode(rb) {
            for (ci, cb) in rm.get_all_bytes(1).into_iter().enumerate() {
                if ci < series_count {
                    if let Ok(cm) = RawMessage::decode(cb) {
                        let val = cm
                            .get_f64(1)
                            .or_else(|| cm.get_f32(1).map(|f| f as f64))
                            .unwrap_or(0.0);
                        series_vals[ci].push(val);
                    }
                }
            }
        }
    }
    let mut series = Vec::with_capacity(series_count);
    for (i, vals) in series_vals.into_iter().enumerate() {
        let name = col_names
            .get(i)
            .cloned()
            .unwrap_or_else(|| format!("Series {}", i + 1));
        series.push(ChartSeries::new(&name, vals));
    }
    (categories, series)
}

pub fn encode_chart_archive_objects(chart: &PagesChart) -> Vec<ArchiveObject> {
    let aux_base = chart.chart_id.0.saturating_mul(8).saturating_add(850_000);
    let mediator_id = ObjectId(aux_base + 1);
    let grid_id = ObjectId(aux_base + 2);

    let grid_obj = encode_chart_grid_5002(grid_id, &chart.spec);

    let mut med_msg = RawMessage::default();
    med_msg.set_bytes(1, encode_reference(chart.chart_id));
    med_msg.set_bytes(2, encode_reference(grid_id));
    let mut med_obj =
        ArchiveObject::new_single(mediator_id, MSG_CHART_MEDIATOR, vec![1, 0, 6], med_msg);
    med_obj.set_object_references(vec![chart.chart_id, grid_id]);

    let mut msg = RawMessage::default();
    msg.set_str(1, &chart.spec.title);
    if !chart.spec.subtitle.is_empty() {
        msg.set_str(2, &chart.spec.subtitle);
    }
    msg.set_varint(3, chart.spec.kind as u64);
    msg.set_f64(4, chart.x_pt as f64);
    msg.set_f64(5, chart.y_pt as f64);
    msg.set_f64(6, chart.spec.width_pt as f64);
    msg.set_f64(7, chart.spec.height_pt as f64);
    msg.set_varint(8, chart.z_order as u64);
    msg.set_varint(9, chart.spec.palette as u64);
    msg.set_varint(10, chart.spec.legend as u64);
    msg.set_f64(11, chart.spec.donut_inner_ratio as f64);
    msg.set_f64(12, chart.spec.bar_gap_ratio as f64);
    msg.set_varint(13, chart.spec.max_lttb_points_per_series as u64);

    match chart.anchor {
        ShapeAnchor::PageFloating { page_index } => {
            msg.set_varint(14, 0);
            msg.set_varint(15, page_index as u64);
        }
        ShapeAnchor::TextAnchored {
            attachment_id,
            anchor_utf16,
        } => {
            msg.set_varint(14, 1);
            msg.set_varint(15, anchor_utf16 as u64);
            msg.set_varint(16, attachment_id.0);
        }
    }

    let cat_bytes: Vec<Vec<u8>> = chart
        .spec
        .categories
        .iter()
        .map(|s| s.as_bytes().to_vec())
        .collect();
    if !cat_bytes.is_empty() {
        msg.replace_repeated_bytes(17, cat_bytes);
    }
    if let Some(ref cb) = chart.spec.category_binding {
        msg.set_str(18, &cb.to_qualified_a1());
    }

    msg.set_bytes(19, encode_axis_msg(&chart.spec.x_axis).encode());
    msg.set_bytes(20, encode_axis_msg(&chart.spec.primary_y_axis).encode());
    msg.set_bytes(21, encode_axis_msg(&chart.spec.secondary_y_axis).encode());

    let mut ser_blobs = Vec::with_capacity(chart.spec.series.len());
    for ser in &chart.spec.series {
        let mut sm = RawMessage::default();
        sm.set_str(1, &ser.name);
        if !ser.values.is_empty() {
            sm.set_bytes(2, pack_f64_vec_le(&ser.values));
        }
        if !ser.x_values.is_empty() {
            sm.set_bytes(3, pack_f64_vec_le(&ser.x_values));
        }
        if !ser.bubble_sizes.is_empty() {
            sm.set_bytes(4, pack_f64_vec_le(&ser.bubble_sizes));
        }
        sm.set_varint(5, ser.axis_role as u64);
        sm.set_varint(6, ser.combo_glyph as u64);
        if let Some(col) = ser.color_override_rgba {
            sm.set_varint(7, col as u64);
        }
        sm.set_varint(8, ser.marker as u64);
        sm.set_varint(9, ser.curve as u64);
        sm.set_bool(10, ser.show_data_labels);
        sm.set_f64(11, ser.explode_pie_ratio as f64);
        let (tk, tp) = ser.trendline.to_wire_pair();
        sm.set_varint(12, tk as u64);
        sm.set_varint(13, tp as u64);
        let (ek, ev) = ser.error_bars.to_wire_pair();
        sm.set_varint(14, ek as u64);
        sm.set_f64(15, ev);
        if let Some(ref vb) = ser.value_binding {
            sm.set_str(16, &vb.to_qualified_a1());
        }
        if let Some(ref xb) = ser.x_binding {
            sm.set_str(17, &xb.to_qualified_a1());
        }
        if let Some(ref sb) = ser.size_binding {
            sm.set_str(18, &sb.to_qualified_a1());
        }
        ser_blobs.push(sm.encode());
    }
    if !ser_blobs.is_empty() {
        msg.replace_repeated_bytes(22, ser_blobs);
    }
    msg.set_bytes(23, encode_reference(mediator_id));
    msg.set_bytes(24, encode_reference(grid_id));

    let mut chart_obj =
        ArchiveObject::new_single(chart.chart_id, MSG_CHART_ARCHIVE, vec![1, 0, 6], msg);
    chart_obj.set_object_references(vec![mediator_id, grid_id]);

    match chart.anchor {
        ShapeAnchor::PageFloating { .. } => vec![chart_obj, med_obj, grid_obj],
        ShapeAnchor::TextAnchored { attachment_id, .. } => {
            let mut att_msg = RawMessage::default();
            att_msg.set_bytes(1, encode_reference(chart.chart_id));
            let mut att_obj = ArchiveObject::new_single(
                attachment_id,
                MSG_DRAWABLE_ATTACHMENT,
                vec![1, 0, 6],
                att_msg,
            );
            att_obj.set_object_references(vec![chart.chart_id]);
            vec![att_obj, chart_obj, med_obj, grid_obj]
        }
    }
}

fn build_tsch_style_store(all_objs: &BTreeMap<ObjectId, &ArchiveObject>) -> TschStyleObjectStore {
    let mut store = TschStyleObjectStore::new();
    for (&oid, &obj) in all_objs {
        if let Some(tid) = obj.primary_type() {
            if matches!(
                tid,
                crate::MSG_PARA_STYLE
                    | MSG_TSCH_CHART_GRID
                    | MSG_TSCH_CHART_STYLE
                    | 5023
                    | MSG_TSCH_LEGEND_STYLE
                    | 5025
                    | MSG_TSCH_AXIS_STYLE
                    | 5027
                    | MSG_TSCH_SERIES_STYLE
                    | 5029
                    | MSG_TSCH_REFERENCE_LINE_STYLE
            ) {
                if let Some(msg) = obj.primary_message() {
                    store.insert(oid.0, tid, msg.encode());
                }
            }
        }
    }
    store
}

fn is_pgx2_synthetic_chart_msg(m: &RawMessage) -> bool {
    m.get_f64(6).is_some()
        || m.get_f64(7).is_some()
        || !m.get_all_bytes(22).is_empty()
        || m.get_bytes(23).is_some()
        || m.get_bytes(24).is_some()
}

pub fn decode_all_charts(
    attachment_anchors: &BTreeMap<ObjectId, u32>,
    all_objs: &BTreeMap<ObjectId, &ArchiveObject>,
) -> Result<Vec<PagesChart>, ModelError> {
    let (charts, _) = decode_all_charts_with_overrides(attachment_anchors, all_objs)?;
    Ok(charts)
}

/// Decodes all charts (both pgx2-synthetic and native `TSCH` `5021..5030`) together with any
/// resolved per-chart `ChartStyleOverrides` sidecar entries.
#[doc(hidden)]
pub fn decode_all_charts_with_overrides(
    attachment_anchors: &BTreeMap<ObjectId, u32>,
    all_objs: &BTreeMap<ObjectId, &ArchiveObject>,
) -> Result<(Vec<PagesChart>, BTreeMap<ObjectId, ChartStyleOverrides>), ModelError> {
    let mut reverse_attach: BTreeMap<ObjectId, (ObjectId, u32)> = BTreeMap::new();
    for (&att_id, &u16_pos) in attachment_anchors {
        if let Some(att_obj) = all_objs.get(&att_id) {
            if att_obj.primary_type() == Some(MSG_DRAWABLE_ATTACHMENT) {
                if let Some(ref_b) = att_obj.primary_message().and_then(|m| m.get_bytes(1)) {
                    if let Ok(target_id) = decode_reference(ref_b) {
                        reverse_attach.insert(target_id, (att_id, u16_pos));
                    }
                }
            }
        }
    }

    let mut tsch_store_opt: Option<TschStyleObjectStore> = None;
    let budget = SecurityBudget::strict_default();
    let mut claimed_grids = BTreeSet::new();
    let mut out = Vec::new();
    let mut overrides_map: BTreeMap<ObjectId, ChartStyleOverrides> = BTreeMap::new();

    for (&oid, &obj) in all_objs {
        if !matches!(
            obj.primary_type(),
            Some(MSG_CHART_ARCHIVE | MSG_CHART_ARCHIVE_LEGACY)
        ) {
            continue;
        }
        let Some(m) = obj.primary_message() else {
            continue;
        };

        if obj.primary_type() == Some(MSG_CHART_ARCHIVE)
            && !is_pgx2_synthetic_chart_msg(m)
            && (m.get_bytes(3).is_some()
                || m.get_bytes(4).is_some()
                || m.get_varint(2).is_some()
                || m.get_bytes(10_000).is_some())
        {
            let store = tsch_store_opt.get_or_insert_with(|| build_tsch_style_store(all_objs));
            let raw_bytes = m.encode();
            match decode_chart_archive_5021(&raw_bytes, store, &budget) {
                Ok(decoded) => {
                    if let Some(model_b) = m.get_bytes(3) {
                        if let Ok(model_m) = RawMessage::decode(model_b) {
                            if let Some(grid_ref_b) = model_m.get_bytes(4) {
                                if let Ok(gid) = decode_reference(grid_ref_b) {
                                    claimed_grids.insert(gid);
                                }
                            }
                        }
                    }
                    let anchor = if let Some(&(att_id, u16_pos)) = reverse_attach.get(&oid) {
                        ShapeAnchor::TextAnchored {
                            attachment_id: att_id,
                            anchor_utf16: u16_pos,
                        }
                    } else {
                        ShapeAnchor::PageFloating { page_index: 0 }
                    };
                    overrides_map.insert(oid, decoded.overrides);
                    out.push(PagesChart {
                        chart_id: oid,
                        anchor,
                        x_pt: decoded.x_pt,
                        y_pt: decoded.y_pt,
                        z_order: 1,
                        spec: decoded.spec,
                    });
                    continue;
                }
                Err(TschWireError::Budget(bv)) => return Err(ModelError::Budget(bv)),
                Err(_) => {}
            }
        }

        let title = match m.get_str(1) {
            Ok(Some(s)) => s.to_string(),
            _ => String::new(),
        };
        let subtitle = match m.get_str(2) {
            Ok(Some(s)) => s.to_string(),
            _ => String::new(),
        };
        let kind = ChartKind::from_code(m.get_varint(3).unwrap_or(0) as u32);
        let x_pt = m.get_f64(4).unwrap_or(0.0) as f32;
        let y_pt = m.get_f64(5).unwrap_or(0.0) as f32;
        let width_pt = m.get_f64(6).unwrap_or(440.0) as f32;
        let height_pt = m.get_f64(7).unwrap_or(270.0) as f32;
        let z_order = m.get_varint(8).unwrap_or(1) as u32;
        let palette = ChartPalette::from_code(m.get_varint(9).unwrap_or(0) as u32);
        let legend = LegendPlacement::from_code(m.get_varint(10).unwrap_or(1) as u32);
        let donut_inner_ratio = m.get_f64(11).unwrap_or(0.54) as f32;
        let bar_gap_ratio = m.get_f64(12).unwrap_or(0.26) as f32;
        let max_lttb = m.get_varint(13).unwrap_or(512) as usize;

        let anchor = if let Some(&(att_id, u16_pos)) = reverse_attach.get(&oid) {
            ShapeAnchor::TextAnchored {
                attachment_id: att_id,
                anchor_utf16: u16_pos,
            }
        } else if m.get_varint(14).unwrap_or(0) == 1 {
            ShapeAnchor::TextAnchored {
                attachment_id: ObjectId(m.get_varint(16).unwrap_or(0)),
                anchor_utf16: m.get_varint(15).unwrap_or(0) as u32,
            }
        } else {
            ShapeAnchor::PageFloating {
                page_index: m.get_varint(15).unwrap_or(0) as u32,
            }
        };

        let mut categories = Vec::new();
        for cb in m.get_all_bytes(17) {
            categories.push(String::from_utf8_lossy(cb).into_owned());
        }
        let category_binding = m
            .get_str(18)
            .ok()
            .flatten()
            .and_then(SheetCellSpan::parse_qualified_a1);

        let x_axis = match m.get_bytes(19) {
            Some(b) => decode_axis_msg(&RawMessage::decode(b)?)?,
            None => AxisConfig::default(),
        };
        let primary_y_axis = match m.get_bytes(20) {
            Some(b) => decode_axis_msg(&RawMessage::decode(b)?)?,
            None => AxisConfig::default(),
        };
        let secondary_y_axis = match m.get_bytes(21) {
            Some(b) => decode_axis_msg(&RawMessage::decode(b)?)?,
            None => AxisConfig::default(),
        };

        let mut series = Vec::new();
        for sb in m.get_all_bytes(22) {
            let sm = RawMessage::decode(sb)?;
            let name = sm.get_str(1)?.unwrap_or("").to_string();
            let values = sm.get_bytes(2).map(unpack_f64_vec_le).unwrap_or_default();
            let x_values = sm.get_bytes(3).map(unpack_f64_vec_le).unwrap_or_default();
            let bubble_sizes = sm.get_bytes(4).map(unpack_f64_vec_le).unwrap_or_default();
            let axis_role = ChartAxisRole::from_code(sm.get_varint(5).unwrap_or(0) as u32);
            let combo_glyph = ComboSeriesGlyph::from_code(sm.get_varint(6).unwrap_or(0) as u32);
            let color_override_rgba = sm.get_varint(7).map(|v| v as u32);
            let marker = MarkerSymbol::from_code(sm.get_varint(8).unwrap_or(1) as u32);
            let curve = CurveInterpolation::from_code(sm.get_varint(9).unwrap_or(0) as u32);
            let show_data_labels = sm.get_bool(10).unwrap_or(false);
            let explode_pie_ratio = sm.get_f64(11).unwrap_or(0.0) as f32;
            let trendline = TrendlineKind::from_wire_pair(
                sm.get_varint(12).unwrap_or(0) as u32,
                sm.get_varint(13).unwrap_or(0) as u32,
            );
            let error_bars = ErrorBarSpec::from_wire_pair(
                sm.get_varint(14).unwrap_or(0) as u32,
                sm.get_f64(15).unwrap_or(0.0),
            );
            let value_binding = sm.get_str(16)?.and_then(SheetCellSpan::parse_qualified_a1);
            let x_binding = sm.get_str(17)?.and_then(SheetCellSpan::parse_qualified_a1);
            let size_binding = sm.get_str(18)?.and_then(SheetCellSpan::parse_qualified_a1);
            let mut s = ChartSeries::new(name, values);
            s.x_values = x_values;
            s.bubble_sizes = bubble_sizes;
            s.axis_role = axis_role;
            s.combo_glyph = combo_glyph;
            s.color_override_rgba = color_override_rgba;
            s.marker = marker;
            s.curve = curve;
            s.show_data_labels = show_data_labels;
            s.explode_pie_ratio = explode_pie_ratio;
            s.trendline = trendline;
            s.error_bars = error_bars;
            s.value_binding = value_binding;
            s.x_binding = x_binding;
            s.size_binding = size_binding;
            series.push(s);
        }

        let linked_grid_id = m
            .get_bytes(24)
            .and_then(|b| decode_reference(b).ok())
            .or_else(|| {
                m.get_bytes(23)
                    .and_then(|b| decode_reference(b).ok())
                    .and_then(|mid| all_objs.get(&mid))
                    .and_then(|mo| mo.primary_message())
                    .and_then(|mm| mm.get_bytes(2))
                    .and_then(|b| decode_reference(b).ok())
            })
            .or_else(|| {
                m.get_bytes(2)
                    .and_then(|b| decode_reference(b).ok())
                    .filter(|gid| {
                        all_objs.get(gid).and_then(|go| go.primary_type()) == Some(MSG_CHART_GRID)
                    })
            });

        if let Some(gid) = linked_grid_id {
            claimed_grids.insert(gid);
            if series.is_empty() {
                if let Some(g_obj) = all_objs.get(&gid) {
                    if let Some(gm) = g_obj.primary_message() {
                        let (g_cats, g_series) = decode_chart_grid_5002(gm);
                        if categories.is_empty() {
                            categories = g_cats;
                        }
                        series = g_series;
                    }
                }
            }
        }

        let mut spec = ChartSpec::new(title, kind, width_pt, height_pt);
        spec.subtitle = subtitle;
        spec.palette = palette;
        spec.legend = legend;
        spec.categories = categories;
        spec.category_binding = category_binding;
        spec.x_axis = x_axis;
        spec.primary_y_axis = primary_y_axis;
        spec.secondary_y_axis = secondary_y_axis;
        spec.donut_inner_ratio = donut_inner_ratio;
        spec.bar_gap_ratio = bar_gap_ratio;
        spec.max_lttb_points_per_series = max_lttb;
        spec.series = series;
        out.push(PagesChart {
            chart_id: oid,
            anchor,
            x_pt,
            y_pt,
            z_order,
            spec,
        });
    }

    for (&oid, &obj) in all_objs {
        if obj.primary_type() == Some(MSG_CHART_GRID) && !claimed_grids.contains(&oid) {
            if let Some(gm) = obj.primary_message() {
                let (categories, series) = decode_chart_grid_5002(gm);
                if !series.is_empty() {
                    let mut spec =
                        ChartSpec::new("Chart", ChartKind::ColumnClustered, 360.0, 220.0);
                    spec.categories = categories;
                    spec.series = series;
                    out.push(PagesChart {
                        chart_id: oid,
                        anchor: ShapeAnchor::PageFloating { page_index: 0 },
                        x_pt: 0.0,
                        y_pt: 0.0,
                        z_order: 1,
                        spec,
                    });
                }
            }
        }
    }

    Ok((out, overrides_map))
}

pub fn encode_equation_archive_objects(eq: &PagesEquation) -> Vec<ArchiveObject> {
    let mut metrics = RawMessage::default();
    metrics.set_bool(1, eq.display_mode);
    metrics.set_f64(2, eq.font_size_pt as f64);
    metrics.set_varint(3, eq.color_rgba as u64);
    metrics.set_f64(4, eq.width_pt as f64);
    metrics.set_f64(5, eq.ascent_pt as f64);
    metrics.set_f64(6, eq.descent_pt as f64);
    metrics.set_f64(7, eq.baseline_shift_pt as f64);
    metrics.set_f64(8, eq.x_pt as f64);
    metrics.set_f64(9, eq.y_pt as f64);
    match eq.anchor {
        ShapeAnchor::PageFloating { page_index } => {
            metrics.set_varint(10, 0);
            metrics.set_varint(11, page_index as u64);
        }
        ShapeAnchor::TextAnchored {
            attachment_id,
            anchor_utf16,
        } => {
            metrics.set_varint(10, 1);
            metrics.set_varint(11, anchor_utf16 as u64);
            metrics.set_varint(12, attachment_id.0);
        }
    }

    let mut msg = RawMessage::default();
    msg.set_str(1, &eq.latex_source);
    msg.set_str(2, &eq.mathml);
    msg.set_str(EXT_EQUATION_SOURCE, &eq.latex_source);
    msg.set_f32(EXT_EQUATION_DESCENT, eq.descent_pt);
    msg.set_str(EXT_EQUATION_MATHML, &eq.mathml);
    msg.set_bytes(EXT_EQUATION_METRICS, metrics.encode());

    let eq_obj =
        ArchiveObject::new_single(eq.equation_id, MSG_EQUATION_ARCHIVE, vec![1, 0, 6], msg);

    match eq.anchor {
        ShapeAnchor::PageFloating { .. } => vec![eq_obj],
        ShapeAnchor::TextAnchored { attachment_id, .. } => {
            let mut att_msg = RawMessage::default();
            att_msg.set_bytes(1, encode_reference(eq.equation_id));
            let mut att_obj = ArchiveObject::new_single(
                attachment_id,
                MSG_DRAWABLE_ATTACHMENT,
                vec![1, 0, 6],
                att_msg,
            );
            att_obj.set_object_references(vec![eq.equation_id]);
            vec![att_obj, eq_obj]
        }
    }
}

pub fn decode_all_equations(
    attachment_anchors: &BTreeMap<ObjectId, u32>,
    all_objs: &BTreeMap<ObjectId, &ArchiveObject>,
) -> Result<Vec<PagesEquation>, ModelError> {
    let mut reverse_attach: BTreeMap<ObjectId, (ObjectId, u32)> = BTreeMap::new();
    for (&att_id, &u16_pos) in attachment_anchors {
        if let Some(att_obj) = all_objs.get(&att_id) {
            if att_obj.primary_type() == Some(MSG_DRAWABLE_ATTACHMENT) {
                if let Some(ref_b) = att_obj.primary_message().and_then(|m| m.get_bytes(1)) {
                    if let Ok(target_id) = decode_reference(ref_b) {
                        reverse_attach.insert(target_id, (att_id, u16_pos));
                    }
                }
            }
        }
    }

    let mut out = Vec::new();
    for (&oid, &obj) in all_objs {
        let Some(ptype) = obj.primary_type() else {
            continue;
        };
        let Some(m) = obj.primary_message() else {
            continue;
        };

        let is_3005_eq = ptype == MSG_EQUATION_IMAGE_ARCHIVE
            && (m.get_bytes(EXT_EQUATION_SOURCE).is_some()
                || m.get_bytes(EXT_EQUATION_MATHML).is_some());
        if ptype != MSG_EQUATION_ARCHIVE && ptype != MSG_EQUATION_ARCHIVE_LEGACY && !is_3005_eq {
            continue;
        }

        let ext_src = m.get_str(EXT_EQUATION_SOURCE).ok().flatten().unwrap_or("");
        let ext_mml = m.get_str(EXT_EQUATION_MATHML).ok().flatten().unwrap_or("");
        let mut latex_source = if !ext_src.is_empty() {
            ext_src.to_string()
        } else {
            m.get_str(1).ok().flatten().unwrap_or("").to_string()
        };
        let mut mathml = if !ext_mml.is_empty() {
            ext_mml.to_string()
        } else {
            m.get_str(2).ok().flatten().unwrap_or("").to_string()
        };
        if latex_source.trim_start().starts_with("<math") && mathml.is_empty() {
            mathml = latex_source.clone();
            latex_source.clear();
        }
        if latex_source.is_empty() && mathml.is_empty() {
            continue;
        }

        let metrics_opt = m
            .get_bytes(EXT_EQUATION_METRICS)
            .and_then(|b| RawMessage::decode(b).ok());

        let eq_style_3005 = if is_3005_eq {
            m.get_bytes(EXT_EQUATION_DESCENT)
                .and_then(|b| RawMessage::decode(b).ok())
        } else {
            None
        };
        let eq_size_3005 = if is_3005_eq {
            m.get_bytes(4)
                .and_then(|b| RawMessage::decode(b).ok())
                .and_then(|sm| Some((sm.get_f32(1)?, sm.get_f32(2)?)))
        } else {
            None
        };

        let display_mode = metrics_opt
            .as_ref()
            .and_then(|mm| mm.get_bool(1))
            .or_else(|| {
                if is_3005_eq {
                    Some(
                        mathml.contains("display=\"block\"")
                            || eq_size_3005.is_some_and(|(_, h)| h >= 20.0),
                    )
                } else {
                    m.get_bool(3)
                }
            })
            .unwrap_or(false);
        let font_size_pt = metrics_opt
            .as_ref()
            .and_then(|mm| mm.get_f64(2))
            .map(|v| v as f32)
            .or_else(|| {
                eq_style_3005
                    .as_ref()
                    .and_then(|sm| sm.get_f32(3))
                    .filter(|v| v.is_finite() && *v >= 5.0 && *v <= 72.0)
                    .map(|v| {
                        let scale = if eq_size_3005.is_some_and(|(_, h)| h.is_finite() && h > 36.0)
                        {
                            1.24
                        } else {
                            1.18
                        };
                        (v * scale).clamp(6.0, 72.0)
                    })
            })
            .or_else(|| {
                if is_3005_eq {
                    None
                } else {
                    m.get_f64(4).map(|v| v as f32)
                }
            })
            .unwrap_or(11.0);
        let color_rgba = metrics_opt
            .as_ref()
            .and_then(|mm| mm.get_varint(3))
            .map(|v| v as u32)
            .or_else(|| {
                eq_style_3005.as_ref().and_then(|sm| {
                    sm.get_bytes(7)
                        .and_then(|cb| crate::RgbaColor::from_tsp_color_bytes(cb).ok())
                        .or_else(|| {
                            sm.get_bytes(46)
                                .and_then(|fb| RawMessage::decode(fb).ok())
                                .and_then(|fm| fm.get_bytes(1).map(|b| b.to_vec()))
                                .and_then(|cb| crate::RgbaColor::from_tsp_color_bytes(&cb).ok())
                        })
                        .map(|c| {
                            ((c.r as u32) << 24)
                                | ((c.g as u32) << 16)
                                | ((c.b as u32) << 8)
                                | (c.a as u32)
                        })
                })
            })
            .or_else(|| {
                if is_3005_eq {
                    None
                } else {
                    m.get_varint(5).map(|v| v as u32)
                }
            })
            .unwrap_or(0x0000_00FF);
        let raw_width_pt = metrics_opt
            .as_ref()
            .and_then(|mm| mm.get_f64(4))
            .map(|v| v as f32)
            .or_else(|| eq_size_3005.map(|(w, _)| w))
            .or_else(|| m.get_f64(6).map(|v| v as f32))
            .unwrap_or(24.0);
        let width_pt = if is_3005_eq && !display_mode && raw_width_pt > 8.0 {
            raw_width_pt * 1.22
        } else {
            raw_width_pt
        };
        let descent_pt = if is_3005_eq {
            m.get_f32(EXT_EQUATION_MATHML)
                .filter(|v| v.is_finite() && *v >= 0.0 && *v <= 64.0)
                .or_else(|| eq_size_3005.map(|(_, h)| h * 0.22))
                .unwrap_or(3.0)
        } else {
            m.get_f32(EXT_EQUATION_DESCENT)
                .or_else(|| {
                    metrics_opt
                        .as_ref()
                        .and_then(|mm| mm.get_f64(6))
                        .map(|v| v as f32)
                })
                .or_else(|| m.get_f64(8).map(|v| v as f32))
                .unwrap_or(3.0)
        };
        let raw_ascent_pt = metrics_opt
            .as_ref()
            .and_then(|mm| mm.get_f64(5))
            .map(|v| v as f32)
            .or_else(|| eq_size_3005.map(|(_, h)| (h - descent_pt).max(h * 0.55)))
            .or_else(|| m.get_f64(7).map(|v| v as f32))
            .unwrap_or(10.0);
        let ascent_pt = if is_3005_eq && display_mode && raw_ascent_pt > 14.0 {
            raw_ascent_pt - (raw_ascent_pt - 14.0) * 0.78
        } else {
            raw_ascent_pt
        };
        let baseline_shift_pt = metrics_opt
            .as_ref()
            .and_then(|mm| mm.get_f64(7))
            .or_else(|| m.get_f64(9))
            .unwrap_or(-descent_pt as f64) as f32;
        let x_pt = metrics_opt
            .as_ref()
            .and_then(|mm| mm.get_f64(8))
            .or_else(|| m.get_f64(10))
            .unwrap_or(0.0) as f32;
        let y_pt = metrics_opt
            .as_ref()
            .and_then(|mm| mm.get_f64(9))
            .or_else(|| m.get_f64(11))
            .unwrap_or(0.0) as f32;

        let anchor = if let Some(&(att_id, u16_pos)) = reverse_attach.get(&oid) {
            ShapeAnchor::TextAnchored {
                attachment_id: att_id,
                anchor_utf16: u16_pos,
            }
        } else if let Some(&u16_pos) = attachment_anchors.get(&oid) {
            ShapeAnchor::TextAnchored {
                attachment_id: oid,
                anchor_utf16: u16_pos,
            }
        } else if metrics_opt
            .as_ref()
            .and_then(|mm| mm.get_varint(10))
            .or_else(|| m.get_varint(12))
            .unwrap_or(0)
            == 1
        {
            let anchor_u16 = metrics_opt
                .as_ref()
                .and_then(|mm| mm.get_varint(11))
                .or_else(|| m.get_varint(13))
                .unwrap_or(0) as u32;
            let att_id = metrics_opt
                .as_ref()
                .and_then(|mm| mm.get_varint(12))
                .or_else(|| m.get_varint(14))
                .unwrap_or(0);
            ShapeAnchor::TextAnchored {
                attachment_id: ObjectId(att_id),
                anchor_utf16: anchor_u16,
            }
        } else {
            let page_idx = metrics_opt
                .as_ref()
                .and_then(|mm| mm.get_varint(11))
                .or_else(|| m.get_varint(13))
                .unwrap_or(0) as u32;
            ShapeAnchor::PageFloating {
                page_index: page_idx,
            }
        };

        out.push(PagesEquation {
            equation_id: oid,
            anchor,
            x_pt,
            y_pt,
            latex_source,
            mathml,
            display_mode,
            font_size_pt,
            color_rgba,
            width_pt,
            ascent_pt,
            descent_pt,
            baseline_shift_pt,
        });
    }
    Ok(out)
}
