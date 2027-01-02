#![forbid(unsafe_code)]

use crate::outline::{DesignGlyphOutline, DesignOutlineCmd, DesignPoint};
use crate::sfnt::{
    be_i16_at, be_u16_at, be_u32_at, compute_sfnt_table_checksum, FontError, SfntTag,
};

const EMBEDDED_PEAK_TUPLE: u16 = 0x8000;
const INTERMEDIATE_REGION: u16 = 0x4000;
const PRIVATE_POINT_NUMBERS: u16 = 0x2000;
const TUPLE_INDEX_MASK: u16 = 0x0FFF;

const POINTS_ARE_WORDS: u8 = 0x80;
const POINT_RUN_COUNT_MASK: u8 = 0x7F;

const DELTAS_ARE_ZERO: u8 = 0x80;
const DELTAS_ARE_WORDS: u8 = 0x40;
const DELTA_RUN_COUNT_MASK: u8 = 0x3F;

const MAX_GVAR_AXES: usize = 64;
const MAX_GVAR_SHARED_TUPLES: usize = 4096;
const MAX_GVAR_TUPLE_VARIATIONS: usize = 512;

/// Rounded `gvar` variation deltas for raw TrueType simple glyph points and 4 phantom points.
#[derive(Debug, Clone)]
pub(crate) struct RawGlyphDeltas {
    pub dx: Vec<i32>,
    pub dy: Vec<i32>,
    pub phantom_dx: [i32; 4],
    pub phantom_dy: [i32; 4],
}

/// Rounded `gvar` variation deltas for TrueType composite glyph component offsets and 4 phantom points.
#[derive(Debug, Clone)]
pub(crate) struct CompoundGlyphDeltas {
    pub comp_dx: Vec<i32>,
    pub comp_dy: Vec<i32>,
    pub phantom_dx: [i32; 4],
    pub phantom_dy: [i32; 4],
}

#[derive(Debug, Clone)]
pub struct GvarTable {
    pub axis_count: u16,
    pub glyph_count: u16,
    shared_tuples: Vec<Vec<i16>>,
    glyph_data_offsets: Vec<usize>,
    data_base: usize,
}

impl GvarTable {
    pub fn parse(raw: &[u8]) -> Result<Self, FontError> {
        if raw.len() < 20 {
            return Err(FontError::CorruptTable {
                tag: SfntTag::GVAR,
                detail: "gvar table under 20 bytes",
            });
        }
        let major = be_u16_at(raw, 0).unwrap_or(0);
        if major != 1 {
            return Err(FontError::UnsupportedTableVersion {
                tag: SfntTag::GVAR,
                major,
                minor: be_u16_at(raw, 2).unwrap_or(0),
            });
        }
        let axis_count = be_u16_at(raw, 4).unwrap_or(0);
        let shared_tuple_count = be_u16_at(raw, 6).unwrap_or(0) as usize;
        let shared_tuples_off = be_u32_at(raw, 8).unwrap_or(0) as usize;
        let glyph_count = be_u16_at(raw, 12).unwrap_or(0);
        let flags = be_u16_at(raw, 14).unwrap_or(0);
        let data_base = be_u32_at(raw, 16).unwrap_or(0) as usize;

        let ac = axis_count as usize;
        if ac == 0 || ac > MAX_GVAR_AXES || glyph_count == 0 || data_base > raw.len() {
            return Err(FontError::CorruptTable {
                tag: SfntTag::GVAR,
                detail: "invalid gvar header counts",
            });
        }
        if shared_tuple_count > MAX_GVAR_SHARED_TUPLES {
            return Err(FontError::CorruptTable {
                tag: SfntTag::GVAR,
                detail: "gvar sharedTupleCount exceeds safety cap",
            });
        }

        let mut shared_tuples = Vec::with_capacity(shared_tuple_count);
        if shared_tuple_count > 0 {
            let shared_bytes = shared_tuple_count
                .checked_mul(ac)
                .and_then(|v| v.checked_mul(2))
                .and_then(|b| shared_tuples_off.checked_add(b))
                .ok_or(FontError::CorruptTable {
                    tag: SfntTag::GVAR,
                    detail: "gvar shared tuples offset overflow",
                })?;
            if shared_bytes > raw.len() {
                return Err(FontError::CorruptTable {
                    tag: SfntTag::GVAR,
                    detail: "gvar shared tuples array out of bounds",
                });
            }
            for t in 0..shared_tuple_count {
                let mut coords = Vec::with_capacity(ac);
                for a in 0..ac {
                    let p = shared_tuples_off + (t * ac + a) * 2;
                    coords.push(be_i16_at(raw, p).unwrap_or(0));
                }
                shared_tuples.push(coords);
            }
        }

        let offset_count = (glyph_count as usize) + 1;
        let long_offsets = (flags & 1) != 0;
        let off_bytes = offset_count
            .checked_mul(if long_offsets { 4 } else { 2 })
            .ok_or(FontError::CorruptTable {
                tag: SfntTag::GVAR,
                detail: "gvar offset table overflow",
            })?;
        if 20usize
            .checked_add(off_bytes)
            .is_none_or(|end| end > raw.len())
        {
            return Err(FontError::CorruptTable {
                tag: SfntTag::GVAR,
                detail: "gvar glyphVariationDataOffsets truncated",
            });
        }

        let mut glyph_data_offsets = Vec::with_capacity(offset_count);
        let mut prev_rel = 0usize;
        for i in 0..offset_count {
            let rel = if long_offsets {
                be_u32_at(raw, 20 + i * 4).unwrap_or(0) as usize
            } else {
                (be_u16_at(raw, 20 + i * 2).unwrap_or(0) as usize) * 2
            };
            if rel < prev_rel || data_base.checked_add(rel).is_none_or(|abs| abs > raw.len()) {
                return Err(FontError::CorruptTable {
                    tag: SfntTag::GVAR,
                    detail: "gvar glyphVariationDataOffsets invalid or out of bounds",
                });
            }
            prev_rel = rel;
            glyph_data_offsets.push(rel);
        }

        Ok(Self {
            axis_count,
            glyph_count,
            shared_tuples,
            glyph_data_offsets,
            data_base,
        })
    }

    fn glyph_variation_slice<'a>(&self, gvar_raw: &'a [u8], glyph_id: u16) -> Option<&'a [u8]> {
        if glyph_id >= self.glyph_count {
            return None;
        }
        let idx = glyph_id as usize;
        let rel0 = *self.glyph_data_offsets.get(idx)?;
        let rel1 = *self.glyph_data_offsets.get(idx + 1)?;
        if rel1 <= rel0 {
            return None;
        }
        let start = self.data_base.checked_add(rel0)?;
        let end = self.data_base.checked_add(rel1)?;
        let gdata = gvar_raw.get(start..end)?;
        if gdata.len() < 4 {
            return None;
        }
        Some(gdata)
    }

    /// Computes variation deltas on raw pre-expansion TrueType simple glyph points plus 4 phantom points.
    pub(crate) fn compute_simple_glyph_deltas(
        &self,
        gvar_raw: &[u8],
        glyph_id: u16,
        norm_coords_q14: &[i16],
        orig_points: &[DesignPoint],
        end_pts: &[usize],
    ) -> Option<RawGlyphDeltas> {
        if norm_coords_q14.is_empty() || norm_coords_q14.iter().all(|&c| c == 0) {
            return None;
        }
        let gdata = self.glyph_variation_slice(gvar_raw, glyph_id)?;
        let num_pts = orig_points.len();
        let total_with_phantoms = num_pts.checked_add(4)?;
        let (acc_dx_q14, acc_dy_q14) = self.accumulate_glyph_deltas(
            gdata,
            norm_coords_q14,
            num_pts,
            total_with_phantoms,
            Some((orig_points, end_pts)),
        )?;

        let mut dx = Vec::with_capacity(num_pts);
        let mut dy = Vec::with_capacity(num_pts);
        for (&ax, &ay) in acc_dx_q14.iter().zip(acc_dy_q14.iter()).take(num_pts) {
            dx.push(round_q14_to_i32(ax));
            dy.push(round_q14_to_i32(ay));
        }
        let mut phantom_dx = [0i32; 4];
        let mut phantom_dy = [0i32; 4];
        for (p, (pdx, pdy)) in phantom_dx.iter_mut().zip(phantom_dy.iter_mut()).enumerate() {
            *pdx = round_q14_to_i32(acc_dx_q14[num_pts + p]);
            *pdy = round_q14_to_i32(acc_dy_q14[num_pts + p]);
        }
        Some(RawGlyphDeltas {
            dx,
            dy,
            phantom_dx,
            phantom_dy,
        })
    }

    /// Computes variation deltas for TrueType composite glyph component offsets plus 4 phantom points.
    pub(crate) fn compute_compound_glyph_deltas(
        &self,
        gvar_raw: &[u8],
        glyph_id: u16,
        norm_coords_q14: &[i16],
        component_count: usize,
    ) -> Option<CompoundGlyphDeltas> {
        if norm_coords_q14.is_empty() || norm_coords_q14.iter().all(|&c| c == 0) {
            return None;
        }
        let gdata = self.glyph_variation_slice(gvar_raw, glyph_id)?;
        let total_with_phantoms = component_count.checked_add(4)?;
        let (acc_dx_q14, acc_dy_q14) = self.accumulate_glyph_deltas(
            gdata,
            norm_coords_q14,
            component_count,
            total_with_phantoms,
            None,
        )?;

        let mut comp_dx = Vec::with_capacity(component_count);
        let mut comp_dy = Vec::with_capacity(component_count);
        for (&ax, &ay) in acc_dx_q14
            .iter()
            .zip(acc_dy_q14.iter())
            .take(component_count)
        {
            comp_dx.push(round_q14_to_i32(ax));
            comp_dy.push(round_q14_to_i32(ay));
        }
        let mut phantom_dx = [0i32; 4];
        let mut phantom_dy = [0i32; 4];
        for (p, (pdx, pdy)) in phantom_dx.iter_mut().zip(phantom_dy.iter_mut()).enumerate() {
            *pdx = round_q14_to_i32(acc_dx_q14[component_count + p]);
            *pdy = round_q14_to_i32(acc_dy_q14[component_count + p]);
        }
        Some(CompoundGlyphDeltas {
            comp_dx,
            comp_dy,
            phantom_dx,
            phantom_dy,
        })
    }

    fn accumulate_glyph_deltas(
        &self,
        gdata: &[u8],
        norm_coords_q14: &[i16],
        num_primary: usize,
        total_with_phantoms: usize,
        simple_iup: Option<(&[DesignPoint], &[usize])>,
    ) -> Option<(Vec<i64>, Vec<i64>)> {
        let tuple_cnt_raw = be_u16_at(gdata, 0)?;
        let has_shared_pts = (tuple_cnt_raw & 0x8000) != 0;
        let tuple_cnt = (tuple_cnt_raw & 0x0FFF) as usize;
        let serialized_off = be_u16_at(gdata, 2)? as usize;
        if tuple_cnt == 0 || serialized_off >= gdata.len() {
            return None;
        }

        let mut ser_cursor = serialized_off;
        let shared_points = if has_shared_pts {
            unpack_point_numbers(gdata, &mut ser_cursor, total_with_phantoms)?
        } else {
            Vec::new()
        };

        let ac = self.axis_count as usize;
        let mut hdr_cursor = 4usize;
        let mut acc_dx_q14 = vec![0i64; total_with_phantoms];
        let mut acc_dy_q14 = vec![0i64; total_with_phantoms];
        let mut any_applied = false;

        for _ in 0..tuple_cnt.min(MAX_GVAR_TUPLE_VARIATIONS) {
            if hdr_cursor.checked_add(4).is_none_or(|e| e > gdata.len()) {
                break;
            }
            let var_data_size = be_u16_at(gdata, hdr_cursor)? as usize;
            let tuple_index = be_u16_at(gdata, hdr_cursor + 2)?;
            hdr_cursor += 4;

            let mut peak: Vec<i16> = Vec::with_capacity(ac);
            if (tuple_index & EMBEDDED_PEAK_TUPLE) != 0 {
                let peak_bytes = ac.checked_mul(2)?;
                if hdr_cursor
                    .checked_add(peak_bytes)
                    .is_none_or(|e| e > gdata.len())
                {
                    break;
                }
                for a in 0..ac {
                    peak.push(be_i16_at(gdata, hdr_cursor + a * 2).unwrap_or(0));
                }
                hdr_cursor += peak_bytes;
            } else {
                let st_idx = (tuple_index & TUPLE_INDEX_MASK) as usize;
                if let Some(st) = self.shared_tuples.get(st_idx) {
                    peak.extend_from_slice(st);
                } else {
                    ser_cursor = ser_cursor.saturating_add(var_data_size).min(gdata.len());
                    continue;
                }
            }

            let mut inter_start: Option<Vec<i16>> = None;
            let mut inter_end: Option<Vec<i16>> = None;
            if (tuple_index & INTERMEDIATE_REGION) != 0 {
                let inter_bytes = ac.checked_mul(4)?;
                if hdr_cursor
                    .checked_add(inter_bytes)
                    .is_none_or(|e| e > gdata.len())
                {
                    break;
                }
                let mut sv = Vec::with_capacity(ac);
                let mut ev = Vec::with_capacity(ac);
                for a in 0..ac {
                    sv.push(be_i16_at(gdata, hdr_cursor + a * 2).unwrap_or(0));
                    ev.push(be_i16_at(gdata, hdr_cursor + (ac + a) * 2).unwrap_or(0));
                }
                hdr_cursor += inter_bytes;
                inter_start = Some(sv);
                inter_end = Some(ev);
            }

            let tuple_ser_end = ser_cursor.saturating_add(var_data_size).min(gdata.len());
            let scalar_q14 = compute_tuple_scalar_q14(
                &peak,
                inter_start.as_deref(),
                inter_end.as_deref(),
                norm_coords_q14,
            );
            if scalar_q14 == 0 {
                ser_cursor = tuple_ser_end;
                continue;
            }

            let tuple_slice = &gdata[..tuple_ser_end];
            let mut local_ser = ser_cursor;
            let active_pts = if (tuple_index & PRIVATE_POINT_NUMBERS) != 0 {
                match unpack_point_numbers(tuple_slice, &mut local_ser, total_with_phantoms) {
                    Some(v) => v,
                    None => {
                        ser_cursor = tuple_ser_end;
                        continue;
                    }
                }
            } else {
                shared_points.clone()
            };

            let delta_cnt = if active_pts.is_empty() {
                total_with_phantoms
            } else {
                active_pts.len()
            };
            let Some(dx_vals) = unpack_deltas(tuple_slice, &mut local_ser, delta_cnt) else {
                ser_cursor = tuple_ser_end;
                continue;
            };
            let Some(dy_vals) = unpack_deltas(tuple_slice, &mut local_ser, delta_cnt) else {
                ser_cursor = tuple_ser_end;
                continue;
            };

            any_applied = true;
            if active_pts.is_empty() {
                for p_i in 0..total_with_phantoms {
                    acc_dx_q14[p_i] = acc_dx_q14[p_i]
                        .saturating_add((dx_vals[p_i] as i64).saturating_mul(scalar_q14 as i64));
                    acc_dy_q14[p_i] = acc_dy_q14[p_i]
                        .saturating_add((dy_vals[p_i] as i64).saturating_mul(scalar_q14 as i64));
                }
            } else {
                let mut touched = vec![false; num_primary];
                let mut local_dx = vec![0i32; total_with_phantoms];
                let mut local_dy = vec![0i32; total_with_phantoms];
                for (slot, &pt_idx) in active_pts.iter().enumerate() {
                    let pi = pt_idx as usize;
                    if pi < num_primary {
                        touched[pi] = true;
                        local_dx[pi] = dx_vals[slot];
                        local_dy[pi] = dy_vals[slot];
                    } else if pi < total_with_phantoms {
                        local_dx[pi] = dx_vals[slot];
                        local_dy[pi] = dy_vals[slot];
                    }
                }
                if let Some((orig_points, end_pts)) = simple_iup {
                    interpolate_raw_points_iup(
                        orig_points,
                        end_pts,
                        &touched,
                        &mut local_dx[..num_primary],
                        &mut local_dy[..num_primary],
                    );
                }
                for p_i in 0..total_with_phantoms {
                    acc_dx_q14[p_i] = acc_dx_q14[p_i]
                        .saturating_add((local_dx[p_i] as i64).saturating_mul(scalar_q14 as i64));
                    acc_dy_q14[p_i] = acc_dy_q14[p_i]
                        .saturating_add((local_dy[p_i] as i64).saturating_mul(scalar_q14 as i64));
                }
            }

            ser_cursor = tuple_ser_end;
        }

        if any_applied {
            Some((acc_dx_q14, acc_dy_q14))
        } else {
            None
        }
    }

    pub fn apply_variation_to_outline(
        &self,
        gvar_raw: &[u8],
        glyph_id: u16,
        norm_coords_q14: &[i16],
        outline: &mut DesignGlyphOutline,
    ) {
        if norm_coords_q14.is_empty()
            || norm_coords_q14.iter().all(|&c| c == 0)
            || glyph_id >= self.glyph_count
            || outline.commands.is_empty()
        {
            return;
        }
        let Some(gdata) = self.glyph_variation_slice(gvar_raw, glyph_id) else {
            return;
        };

        let orig_pts = collect_outline_points(&outline.commands);
        let num_pts = orig_pts.len();
        if num_pts == 0 {
            return;
        }
        let total_with_phantoms = num_pts + 4;

        let mut raw_points = Vec::with_capacity(num_pts);
        let mut end_pts = Vec::new();
        let mut last_cid: Option<usize> = None;
        for (idx, &(pt, cid)) in orig_pts.iter().enumerate() {
            raw_points.push(pt);
            if let Some(prev) = last_cid {
                if cid != prev {
                    end_pts.push(idx - 1);
                }
            }
            last_cid = Some(cid);
        }
        if !raw_points.is_empty() {
            end_pts.push(raw_points.len() - 1);
        }

        let Some((acc_dx_q14, acc_dy_q14)) = self.accumulate_glyph_deltas(
            gdata,
            norm_coords_q14,
            num_pts,
            total_with_phantoms,
            Some((&raw_points, &end_pts)),
        ) else {
            return;
        };

        apply_deltas_to_outline_commands(
            &mut outline.commands,
            &acc_dx_q14[..num_pts],
            &acc_dy_q14[..num_pts],
        );
        outline.recompute_control_bounds();
    }
}

#[inline]
const fn round_q14_to_i32(v: i64) -> i32 {
    let q = if v >= 0 {
        (v + 8_192) / 16_384
    } else {
        (v - 8_192) / 16_384
    };
    if q > i32::MAX as i64 {
        i32::MAX
    } else if q < i32::MIN as i64 {
        i32::MIN
    } else {
        q as i32
    }
}

fn compute_tuple_scalar_q14(
    peak: &[i16],
    inter_start: Option<&[i16]>,
    inter_end: Option<&[i16]>,
    coords: &[i16],
) -> i32 {
    let mut scalar: i64 = 16_384;
    for (a, &pk) in peak.iter().enumerate() {
        if pk == 0 {
            continue;
        }
        let c = coords.get(a).copied().unwrap_or(0);
        if c == 0 {
            return 0;
        }
        let (st, en) = match (inter_start, inter_end) {
            (Some(sv), Some(ev)) => (sv[a], ev[a]),
            _ => (pk.min(0), pk.max(0)),
        };
        if st > pk || pk > en || (st < 0 && en > 0 && pk != 0) {
            continue;
        }
        if c == pk {
            continue;
        }
        if c <= st || c >= en {
            return 0;
        }
        let s = if c < pk {
            (((c as i64 - st as i64) << 14) + ((pk as i64 - st as i64) / 2))
                / (pk as i64 - st as i64).max(1)
        } else {
            (((en as i64 - c as i64) << 14) + ((en as i64 - pk as i64) / 2))
                / (en as i64 - pk as i64).max(1)
        };
        scalar = (scalar * s + 8_192) >> 14;
        if scalar == 0 {
            return 0;
        }
    }
    scalar as i32
}

fn unpack_point_numbers(raw: &[u8], pos: &mut usize, max_pts: usize) -> Option<Vec<u16>> {
    let b0 = *raw.get(*pos)?;
    *pos += 1;
    if b0 == 0 {
        return Some(Vec::new());
    }
    let total = if (b0 & 0x80) == 0 {
        b0 as usize
    } else {
        let b1 = *raw.get(*pos)? as usize;
        *pos += 1;
        (((b0 & 0x7F) as usize) << 8) | b1
    };
    if total > max_pts.saturating_add(64) {
        return None;
    }
    let mut out = Vec::with_capacity(total);
    let mut acc: u16 = 0;
    while out.len() < total {
        let ctrl = *raw.get(*pos)?;
        *pos += 1;
        let words = (ctrl & POINTS_ARE_WORDS) != 0;
        let run_len = ((ctrl & POINT_RUN_COUNT_MASK) as usize) + 1;
        for _ in 0..run_len {
            if out.len() >= total {
                break;
            }
            let delta = if words {
                let v = be_u16_at(raw, *pos)?;
                *pos += 2;
                v
            } else {
                let v = *raw.get(*pos)? as u16;
                *pos += 1;
                v
            };
            acc = acc.wrapping_add(delta);
            out.push(acc);
        }
    }
    Some(out)
}

fn unpack_deltas(raw: &[u8], pos: &mut usize, count: usize) -> Option<Vec<i32>> {
    if count > 65_536 {
        return None;
    }
    let mut out = Vec::with_capacity(count);
    while out.len() < count {
        let ctrl = *raw.get(*pos)?;
        *pos += 1;
        let run_len = ((ctrl & DELTA_RUN_COUNT_MASK) as usize) + 1;
        let cap = (count - out.len()).min(run_len);
        if (ctrl & DELTAS_ARE_ZERO) != 0 {
            out.extend(std::iter::repeat_n(0, cap));
        } else if (ctrl & DELTAS_ARE_WORDS) != 0 {
            for _ in 0..cap {
                let v = be_i16_at(raw, *pos)? as i32;
                *pos += 2;
                out.push(v);
            }
        } else {
            for _ in 0..cap {
                let v = (*raw.get(*pos)? as i8) as i32;
                *pos += 1;
                out.push(v);
            }
        }
    }
    Some(out)
}

fn collect_outline_points(cmds: &[DesignOutlineCmd]) -> Vec<(DesignPoint, usize)> {
    let mut pts = Vec::with_capacity(cmds.len() * 2);
    let mut contour_id = 0usize;
    for &cmd in cmds {
        match cmd {
            DesignOutlineCmd::MoveTo(p) => {
                pts.push((p, contour_id));
            }
            DesignOutlineCmd::LineTo(p) => {
                pts.push((p, contour_id));
            }
            DesignOutlineCmd::QuadTo(c, p) => {
                pts.push((c, contour_id));
                pts.push((p, contour_id));
            }
            DesignOutlineCmd::CubicTo(c1, c2, p) => {
                pts.push((c1, contour_id));
                pts.push((c2, contour_id));
                pts.push((p, contour_id));
            }
            DesignOutlineCmd::Close => {
                contour_id += 1;
            }
        }
    }
    pts
}

fn interpolate_raw_points_iup(
    pts: &[DesignPoint],
    end_pts: &[usize],
    touched: &[bool],
    dx: &mut [i32],
    dy: &mut [i32],
) {
    let n = pts.len();
    let mut start = 0usize;
    for &end_inclusive in end_pts {
        let end = end_inclusive.saturating_add(1).min(n);
        if end > start {
            iup_raw_contour_axis(pts, touched, dx, start, end, true);
            iup_raw_contour_axis(pts, touched, dy, start, end, false);
        }
        start = end;
        if start >= n {
            break;
        }
    }
}

fn iup_raw_contour_axis(
    pts: &[DesignPoint],
    touched: &[bool],
    deltas: &mut [i32],
    start: usize,
    end: usize,
    is_x: bool,
) {
    let touched_in_contour: Vec<usize> = (start..end).filter(|&i| touched[i]).collect();
    if touched_in_contour.is_empty() {
        return;
    }
    if touched_in_contour.len() == 1 {
        let d = deltas[touched_in_contour[0]];
        for slot in deltas.iter_mut().take(end).skip(start) {
            *slot = d;
        }
        return;
    }
    let coord = |idx: usize| -> i32 {
        if is_x {
            pts[idx].x
        } else {
            pts[idx].y
        }
    };
    let k_len = touched_in_contour.len();
    for t_pos in 0..k_len {
        let i0 = touched_in_contour[t_pos];
        let i1 = touched_in_contour[(t_pos + 1) % k_len];
        let c0 = coord(i0);
        let c1 = coord(i1);
        let d0 = deltas[i0];
        let d1 = deltas[i1];
        let (min_c, min_d, max_c, max_d) = if c0 <= c1 {
            (c0, d0, c1, d1)
        } else {
            (c1, d1, c0, d0)
        };

        let mut cur = if i0 + 1 < end { i0 + 1 } else { start };
        while cur != i1 {
            if !touched[cur] {
                let c = coord(cur);
                deltas[cur] = if c <= min_c {
                    min_d
                } else if c >= max_c {
                    max_d
                } else {
                    let span = (max_c as i64 - min_c as i64).max(1);
                    let num = c as i64 - min_c as i64;
                    let diff = max_d as i64 - min_d as i64;
                    let interp = if diff * num >= 0 {
                        (diff * num + span / 2) / span
                    } else {
                        (diff * num - span / 2) / span
                    };
                    (min_d as i64 + interp) as i32
                };
            }
            cur = if cur + 1 < end { cur + 1 } else { start };
        }
    }
}

fn apply_deltas_to_outline_commands(cmds: &mut [DesignOutlineCmd], dx_q14: &[i64], dy_q14: &[i64]) {
    let mut k = 0usize;
    let shift = |p: &mut DesignPoint, idx: usize| {
        let sx = round_q14_to_i32(dx_q14[idx]);
        let sy = round_q14_to_i32(dy_q14[idx]);
        p.x = p.x.saturating_add(sx);
        p.y = p.y.saturating_add(sy);
    };
    for cmd in cmds {
        match cmd {
            DesignOutlineCmd::MoveTo(p) | DesignOutlineCmd::LineTo(p) => {
                if k < dx_q14.len() {
                    shift(p, k);
                    k += 1;
                }
            }
            DesignOutlineCmd::QuadTo(c, p) => {
                if k + 1 < dx_q14.len() {
                    shift(c, k);
                    shift(p, k + 1);
                    k += 2;
                }
            }
            DesignOutlineCmd::CubicTo(c1, c2, p) => {
                if k + 2 < dx_q14.len() {
                    shift(c1, k);
                    shift(c2, k + 1);
                    shift(p, k + 2);
                    k += 3;
                }
            }
            DesignOutlineCmd::Close => {}
        }
    }
}

pub fn assemble_sfnt_binary(mut tables: Vec<(SfntTag, Vec<u8>)>, is_cff: bool) -> Vec<u8> {
    tables.sort_by_key(|t| t.0);
    let num_tables = tables.len() as u16;
    let mut max_pow2 = 1u16;
    let mut entry_sel = 0u16;
    while max_pow2 * 2 <= num_tables.max(1) {
        max_pow2 *= 2;
        entry_sel += 1;
    }
    let search_range = max_pow2 * 16;
    let range_shift = num_tables.saturating_mul(16).saturating_sub(search_range);

    let mut out = Vec::new();
    if is_cff {
        out.extend_from_slice(b"OTTO");
    } else {
        out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    }
    out.extend_from_slice(&num_tables.to_be_bytes());
    out.extend_from_slice(&search_range.to_be_bytes());
    out.extend_from_slice(&entry_sel.to_be_bytes());
    out.extend_from_slice(&range_shift.to_be_bytes());

    let dir_end = 12 + tables.len() * 16;
    out.resize(dir_end, 0);

    let mut head_offset_opt: Option<usize> = None;

    for (idx, (tag, mut payload)) in tables.into_iter().enumerate() {
        while out.len() % 4 != 0 {
            out.push(0);
        }
        let off = out.len();
        if tag == SfntTag::HEAD && payload.len() >= 12 {
            payload[8..12].copy_from_slice(&0u32.to_be_bytes());
            head_offset_opt = Some(off);
        }
        let len = payload.len() as u32;
        let csum = compute_sfnt_table_checksum(&payload, tag == SfntTag::HEAD);
        out.extend_from_slice(&payload);

        let rec = 12 + idx * 16;
        out[rec..rec + 4].copy_from_slice(&tag.to_bytes());
        out[rec + 4..rec + 8].copy_from_slice(&csum.to_be_bytes());
        out[rec + 8..rec + 12].copy_from_slice(&(off as u32).to_be_bytes());
        out[rec + 12..rec + 16].copy_from_slice(&len.to_be_bytes());
    }
    while out.len() % 4 != 0 {
        out.push(0);
    }
    if let Some(head_off) = head_offset_opt {
        let full_sum = compute_sfnt_table_checksum(&out, false);
        let adjustment = 0xB1B0_AFBAu32.wrapping_sub(full_sum);
        out[head_off + 8..head_off + 12].copy_from_slice(&adjustment.to_be_bytes());
    }
    out
}
