#![forbid(unsafe_code)]

use crate::gvar_subset::GvarTable;
use crate::metrics::HmtxTable;
use crate::outline::{DesignGlyphOutline, DesignOutlineCmd, DesignPoint};
use crate::sfnt::{be_i16_at, be_u16_at, be_u32_at, BinaryCursor, FontError, SfntTag};
use pgx2_contracts::SecurityBudget;

const ON_CURVE_POINT: u8 = 0x01;
const X_SHORT_VECTOR: u8 = 0x02;
const Y_SHORT_VECTOR: u8 = 0x04;
const REPEAT_FLAG: u8 = 0x08;
const X_IS_SAME_OR_POSITIVE_X_SHORT_VECTOR: u8 = 0x10;
const Y_IS_SAME_OR_POSITIVE_Y_SHORT_VECTOR: u8 = 0x20;

const ARG_1_AND_2_ARE_WORDS: u16 = 0x0001;
const ARGS_ARE_XY_VALUES: u16 = 0x0002;
const WE_HAVE_A_SCALE: u16 = 0x0008;
const MORE_COMPONENTS: u16 = 0x0020;
const WE_HAVE_AN_XY_SCALE: u16 = 0x0040;
const WE_HAVE_A_TWO_BY_TWO: u16 = 0x0080;
const USE_MY_METRICS: u16 = 0x0200;
const SCALED_COMPONENT_OFFSET: u16 = 0x0800;
const UNSCALED_COMPONENT_OFFSET: u16 = 0x1000;

const MAX_COMPOUND_DEPTH: u8 = 16;
const MAX_COMPOUND_COMPONENTS: usize = 256;
const MAX_GLYPH_POINTS: usize = 32_768;
const MAX_GLYPH_CONTOURS: usize = 4_096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocaFormat {
    ShortOffsets,
    LongOffsets,
}

#[derive(Debug, Clone)]
pub struct LocaTable {
    offsets: Vec<u32>,
}

impl LocaTable {
    pub fn parse(raw: &[u8], index_to_loc_format: i16, num_glyphs: u16) -> Result<Self, FontError> {
        let count = (num_glyphs as usize) + 1;
        let fmt = if index_to_loc_format == 0 {
            LocaFormat::ShortOffsets
        } else {
            LocaFormat::LongOffsets
        };
        let mut offsets = Vec::with_capacity(count);
        match fmt {
            LocaFormat::ShortOffsets => {
                if raw.len() < count * 2 {
                    return Err(FontError::CorruptTable {
                        tag: SfntTag::LOCA,
                        detail: "short loca table truncated",
                    });
                }
                for i in 0..count {
                    let half = be_u16_at(raw, i * 2).unwrap_or(0) as u32;
                    offsets.push(half * 2);
                }
            }
            LocaFormat::LongOffsets => {
                if raw.len() < count * 4 {
                    return Err(FontError::CorruptTable {
                        tag: SfntTag::LOCA,
                        detail: "long loca table truncated",
                    });
                }
                for i in 0..count {
                    offsets.push(be_u32_at(raw, i * 4).unwrap_or(0));
                }
            }
        }
        Ok(Self { offsets })
    }

    #[inline]
    pub fn glyph_range(&self, gid: u16) -> Option<(usize, usize)> {
        let idx = gid as usize;
        let start = *self.offsets.get(idx)? as usize;
        let end = *self.offsets.get(idx + 1)? as usize;
        if end >= start {
            Some((start, end))
        } else {
            None
        }
    }
}

/// Optional TrueType `gvar` variation inputs evaluated on raw pre-expansion glyph points.
#[derive(Clone, Copy)]
pub(crate) struct TrueTypeVariationContext<'a> {
    pub gvar: &'a GvarTable,
    pub gvar_raw: &'a [u8],
    pub norm_coords_q14: &'a [i16],
    pub hmtx: &'a HmtxTable,
}

impl TrueTypeVariationContext<'_> {
    #[inline]
    fn has_active_variation(&self) -> bool {
        !self.norm_coords_q14.is_empty() && self.norm_coords_q14.iter().any(|&c| c != 0)
    }
}

/// Horizontal metrics derived from TrueType `gvar` phantom points or `USE_MY_METRICS`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PhantomHorizontalMetrics {
    pub advance_width: i32,
    pub lsb: i32,
}

#[derive(Debug, Clone, Copy)]
struct ComponentTransform {
    a_q14: i32,
    b_q14: i32,
    c_q14: i32,
    d_q14: i32,
    dx: i32,
    dy: i32,
}

impl ComponentTransform {
    const IDENTITY: Self = Self {
        a_q14: 16_384,
        b_q14: 0,
        c_q14: 0,
        d_q14: 16_384,
        dx: 0,
        dy: 0,
    };

    #[inline]
    fn apply_linear(self, p: DesignPoint) -> DesignPoint {
        let x = p.x as i64;
        let y = p.y as i64;
        let nx = round_q14(x * (self.a_q14 as i64) + y * (self.c_q14 as i64));
        let ny = round_q14(x * (self.b_q14 as i64) + y * (self.d_q14 as i64));
        DesignPoint { x: nx, y: ny }
    }

    #[inline]
    fn apply(self, p: DesignPoint) -> DesignPoint {
        let lin = self.apply_linear(p);
        DesignPoint {
            x: lin.x.saturating_add(self.dx),
            y: lin.y.saturating_add(self.dy),
        }
    }
}

#[inline]
const fn round_q14(v: i64) -> i32 {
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

#[derive(Debug, Clone)]
struct RawDecodedGlyph {
    points: Vec<DesignPoint>,
    flags: Vec<u8>,
    end_pts: Vec<usize>,
    is_compound: bool,
    phantoms: [DesignPoint; 4],
    base_lsb: i32,
    phantom0_dx: i32,
    use_my_metrics_override: Option<PhantomHorizontalMetrics>,
}

#[derive(Debug, Clone, Copy)]
struct CompoundComponentSpec {
    flags: u16,
    comp_gid: u16,
    arg1: i32,
    arg2: i32,
    linear: ComponentTransform,
}

#[derive(Clone, Copy)]
struct GlyphLimits {
    max_points: usize,
    max_contours: usize,
}

impl GlyphLimits {
    fn from_budget(budget: Option<&SecurityBudget>) -> Result<Self, FontError> {
        let max_points = match budget {
            Some(b) => {
                b.validate()?;
                b.max_raster_path_segments().clamp(1, MAX_GLYPH_POINTS)
            }
            None => MAX_GLYPH_POINTS,
        };
        Ok(Self {
            max_points,
            max_contours: MAX_GLYPH_CONTOURS,
        })
    }
}

pub fn decode_truetype_glyph(
    glyf: &[u8],
    loca: &LocaTable,
    num_glyphs: u16,
    glyph_id: u16,
) -> Result<DesignGlyphOutline, FontError> {
    decode_truetype_glyph_varied(glyf, loca, num_glyphs, glyph_id, None, None)
}

/// Decodes a TrueType glyph applying `gvar` deltas on raw points prior to quadratic midpoint expansion.
pub(crate) fn decode_truetype_glyph_varied(
    glyf: &[u8],
    loca: &LocaTable,
    num_glyphs: u16,
    glyph_id: u16,
    var_ctx: Option<TrueTypeVariationContext<'_>>,
    budget: Option<&SecurityBudget>,
) -> Result<DesignGlyphOutline, FontError> {
    if glyph_id >= num_glyphs {
        return Err(FontError::GlyphOutOfRange {
            glyph_id,
            num_glyphs,
        });
    }
    let limits = GlyphLimits::from_budget(budget)?;
    let raw = decode_raw_glyph(glyf, loca, num_glyphs, glyph_id, var_ctx, limits, 0)?;

    let mut out = DesignGlyphOutline::empty(glyph_id);
    out.is_compound = raw.is_compound;
    let mut contour_start = 0usize;
    for &contour_end in &raw.end_pts {
        if contour_end >= contour_start && contour_end < raw.points.len() {
            emit_truetype_contour(
                &raw.points[contour_start..=contour_end],
                &raw.flags[contour_start..=contour_end],
                &mut out,
            );
        }
        contour_start = contour_end.saturating_add(1);
    }
    out.recompute_control_bounds();
    Ok(out)
}

/// Computes `gvar` phantom-point horizontal advance and LSB when `HVAR` is absent.
pub(crate) fn compute_varied_horizontal_metrics(
    glyf: &[u8],
    loca: &LocaTable,
    num_glyphs: u16,
    glyph_id: u16,
    var_ctx: TrueTypeVariationContext<'_>,
) -> Option<PhantomHorizontalMetrics> {
    if !var_ctx.has_active_variation() || glyph_id >= num_glyphs {
        return None;
    }
    let limits = GlyphLimits {
        max_points: MAX_GLYPH_POINTS,
        max_contours: MAX_GLYPH_CONTOURS,
    };
    let raw = decode_raw_glyph(glyf, loca, num_glyphs, glyph_id, Some(var_ctx), limits, 0).ok()?;
    if let Some(umm) = raw.use_my_metrics_override {
        return Some(umm);
    }
    let advance_width = raw.phantoms[1].x.saturating_sub(raw.phantoms[0].x).max(0);
    let lsb = if let Some(min_x) = raw.points.iter().map(|p| p.x).min() {
        min_x
    } else {
        raw.base_lsb.saturating_sub(raw.phantom0_dx)
    };
    Some(PhantomHorizontalMetrics { advance_width, lsb })
}

fn initial_phantoms(
    x_min: i32,
    y_max: i32,
    glyph_id: u16,
    var_ctx: Option<TrueTypeVariationContext<'_>>,
) -> ([DesignPoint; 4], i32) {
    let (base_adv, base_lsb) = match var_ctx {
        Some(v) => (
            v.hmtx.advance_width(glyph_id) as i32,
            v.hmtx.left_side_bearing(glyph_id) as i32,
        ),
        None => (0, 0),
    };
    let pp0_x = x_min.saturating_sub(base_lsb);
    let pp1_x = pp0_x.saturating_add(base_adv);
    (
        [
            DesignPoint::new(pp0_x, 0),
            DesignPoint::new(pp1_x, 0),
            DesignPoint::new(0, y_max),
            DesignPoint::new(0, 0),
        ],
        base_lsb,
    )
}

fn decode_raw_glyph(
    glyf: &[u8],
    loca: &LocaTable,
    num_glyphs: u16,
    glyph_id: u16,
    var_ctx: Option<TrueTypeVariationContext<'_>>,
    limits: GlyphLimits,
    depth: u8,
) -> Result<RawDecodedGlyph, FontError> {
    if depth > MAX_COMPOUND_DEPTH {
        return Err(FontError::OutlineRecursionLimitExceeded(depth));
    }
    if glyph_id >= num_glyphs {
        return Err(FontError::GlyphOutOfRange {
            glyph_id,
            num_glyphs,
        });
    }
    let (start, end) = match loca.glyph_range(glyph_id) {
        Some(r) => r,
        None => {
            return Ok(empty_raw_glyph(glyph_id, var_ctx));
        }
    };
    if start == end {
        return Ok(empty_raw_glyph(glyph_id, var_ctx));
    }
    let slice = glyf.get(start..end).ok_or(FontError::CorruptTable {
        tag: SfntTag::GLYF,
        detail: "glyph slice out of bounds",
    })?;
    if slice.len() < 10 {
        return Ok(empty_raw_glyph(glyph_id, var_ctx));
    }
    let num_contours = be_i16_at(slice, 0).unwrap_or(0);
    if num_contours == 0 {
        return Ok(empty_raw_glyph(glyph_id, var_ctx));
    }
    let x_min = be_i16_at(slice, 2).unwrap_or(0) as i32;
    let y_max = be_i16_at(slice, 8).unwrap_or(0) as i32;

    if num_contours > 0 {
        decode_simple_raw_glyph(
            slice,
            num_contours as usize,
            x_min,
            y_max,
            glyph_id,
            var_ctx,
            limits,
        )
    } else {
        decode_compound_raw_glyph(
            glyf, loca, num_glyphs, slice, x_min, y_max, glyph_id, var_ctx, limits, depth,
        )
    }
}

fn empty_raw_glyph(
    glyph_id: u16,
    var_ctx: Option<TrueTypeVariationContext<'_>>,
) -> RawDecodedGlyph {
    let (mut phantoms, base_lsb) = initial_phantoms(0, 0, glyph_id, var_ctx);
    let mut phantom0_dx = 0i32;
    if let Some(v) = var_ctx {
        if v.has_active_variation() {
            if let Some(deltas) = v.gvar.compute_simple_glyph_deltas(
                v.gvar_raw,
                glyph_id,
                v.norm_coords_q14,
                &[],
                &[],
            ) {
                phantom0_dx = deltas.phantom_dx[0];
                for (p, pt) in phantoms.iter_mut().enumerate() {
                    pt.x = pt.x.saturating_add(deltas.phantom_dx[p]);
                    pt.y = pt.y.saturating_add(deltas.phantom_dy[p]);
                }
            }
        }
    }
    RawDecodedGlyph {
        points: Vec::new(),
        flags: Vec::new(),
        end_pts: Vec::new(),
        is_compound: false,
        phantoms,
        base_lsb,
        phantom0_dx,
        use_my_metrics_override: None,
    }
}

fn decode_simple_raw_glyph(
    slice: &[u8],
    num_contours: usize,
    x_min: i32,
    y_max: i32,
    glyph_id: u16,
    var_ctx: Option<TrueTypeVariationContext<'_>>,
    limits: GlyphLimits,
) -> Result<RawDecodedGlyph, FontError> {
    if num_contours > limits.max_contours {
        return Err(FontError::CorruptTable {
            tag: SfntTag::GLYF,
            detail: "simple glyph contour count exceeds safety cap",
        });
    }
    let mut cur = BinaryCursor::at(slice, 10).ok_or(FontError::CorruptTable {
        tag: SfntTag::GLYF,
        detail: "simple glyph header truncated",
    })?;
    if cur.remaining() < num_contours.saturating_mul(2).saturating_add(2) {
        return Err(FontError::CorruptTable {
            tag: SfntTag::GLYF,
            detail: "endPtsOfContours truncated",
        });
    }
    let mut end_pts = Vec::with_capacity(num_contours);
    let mut prev_end: Option<usize> = None;
    for _ in 0..num_contours {
        let ep = cur.read_u16().unwrap_or(0) as usize;
        if let Some(pe) = prev_end {
            if ep < pe {
                return Err(FontError::CorruptTable {
                    tag: SfntTag::GLYF,
                    detail: "non-monotonic endPtsOfContours",
                });
            }
        }
        prev_end = Some(ep);
        end_pts.push(ep);
    }
    let total_points = match end_pts.last() {
        Some(&last) => last + 1,
        None => return Ok(empty_raw_glyph(glyph_id, var_ctx)),
    };
    if total_points > limits.max_points {
        return Err(FontError::CorruptTable {
            tag: SfntTag::GLYF,
            detail: "simple glyph point count exceeds safety cap",
        });
    }

    let insn_len = cur.read_u16().ok_or(FontError::CorruptTable {
        tag: SfntTag::GLYF,
        detail: "missing instructionLength",
    })? as usize;
    cur.skip(insn_len).ok_or(FontError::CorruptTable {
        tag: SfntTag::GLYF,
        detail: "instructions extend past glyph slice",
    })?;

    let mut flags = Vec::with_capacity(total_points);
    while flags.len() < total_points {
        let f = cur.read_u8().ok_or(FontError::CorruptTable {
            tag: SfntTag::GLYF,
            detail: "truncated simple glyph flags",
        })?;
        flags.push(f);
        if (f & REPEAT_FLAG) != 0 {
            let repeat = cur.read_u8().ok_or(FontError::CorruptTable {
                tag: SfntTag::GLYF,
                detail: "truncated flag repeat count",
            })? as usize;
            let cap = (total_points - flags.len()).min(repeat);
            for _ in 0..cap {
                flags.push(f);
            }
        }
    }

    let mut xs = Vec::with_capacity(total_points);
    let mut cur_x: i32 = 0;
    for &f in &flags {
        if (f & X_SHORT_VECTOR) != 0 {
            let dx = cur.read_u8().ok_or(FontError::CorruptTable {
                tag: SfntTag::GLYF,
                detail: "truncated short X coordinate",
            })? as i32;
            if (f & X_IS_SAME_OR_POSITIVE_X_SHORT_VECTOR) != 0 {
                cur_x = cur_x.saturating_add(dx);
            } else {
                cur_x = cur_x.saturating_sub(dx);
            }
        } else if (f & X_IS_SAME_OR_POSITIVE_X_SHORT_VECTOR) == 0 {
            let dx = cur.read_i16().ok_or(FontError::CorruptTable {
                tag: SfntTag::GLYF,
                detail: "truncated i16 X coordinate",
            })? as i32;
            cur_x = cur_x.saturating_add(dx);
        }
        xs.push(cur_x);
    }

    let mut points = Vec::with_capacity(total_points);
    let mut cur_y: i32 = 0;
    for (idx, &f) in flags.iter().enumerate() {
        if (f & Y_SHORT_VECTOR) != 0 {
            let dy = cur.read_u8().ok_or(FontError::CorruptTable {
                tag: SfntTag::GLYF,
                detail: "truncated short Y coordinate",
            })? as i32;
            if (f & Y_IS_SAME_OR_POSITIVE_Y_SHORT_VECTOR) != 0 {
                cur_y = cur_y.saturating_add(dy);
            } else {
                cur_y = cur_y.saturating_sub(dy);
            }
        } else if (f & Y_IS_SAME_OR_POSITIVE_Y_SHORT_VECTOR) == 0 {
            let dy = cur.read_i16().ok_or(FontError::CorruptTable {
                tag: SfntTag::GLYF,
                detail: "truncated i16 Y coordinate",
            })? as i32;
            cur_y = cur_y.saturating_add(dy);
        }
        points.push(DesignPoint::new(xs[idx], cur_y));
    }

    let (mut phantoms, base_lsb) = initial_phantoms(x_min, y_max, glyph_id, var_ctx);
    let mut phantom0_dx = 0i32;

    if let Some(v) = var_ctx {
        if v.has_active_variation() {
            if let Some(deltas) = v.gvar.compute_simple_glyph_deltas(
                v.gvar_raw,
                glyph_id,
                v.norm_coords_q14,
                &points,
                &end_pts,
            ) {
                phantom0_dx = deltas.phantom_dx[0];
                for (i, pt) in points.iter_mut().enumerate() {
                    pt.x =
                        pt.x.saturating_add(deltas.dx[i])
                            .saturating_sub(phantom0_dx);
                    pt.y = pt.y.saturating_add(deltas.dy[i]);
                }
                for (p, pt) in phantoms.iter_mut().enumerate() {
                    pt.x = pt.x.saturating_add(deltas.phantom_dx[p]);
                    pt.y = pt.y.saturating_add(deltas.phantom_dy[p]);
                }
            }
        }
    }

    Ok(RawDecodedGlyph {
        points,
        flags,
        end_pts,
        is_compound: false,
        phantoms,
        base_lsb,
        phantom0_dx,
        use_my_metrics_override: None,
    })
}

#[allow(clippy::too_many_arguments)]
fn decode_compound_raw_glyph(
    glyf: &[u8],
    loca: &LocaTable,
    num_glyphs: u16,
    slice: &[u8],
    x_min: i32,
    y_max: i32,
    glyph_id: u16,
    var_ctx: Option<TrueTypeVariationContext<'_>>,
    limits: GlyphLimits,
    depth: u8,
) -> Result<RawDecodedGlyph, FontError> {
    let mut cur = BinaryCursor::at(slice, 10).ok_or(FontError::CorruptTable {
        tag: SfntTag::GLYF,
        detail: "compound glyph header truncated",
    })?;

    let mut specs = Vec::new();
    loop {
        if specs.len() >= MAX_COMPOUND_COMPONENTS {
            return Err(FontError::CorruptTable {
                tag: SfntTag::GLYF,
                detail: "compound glyph component count exceeds 256",
            });
        }
        let flags = cur.read_u16().ok_or(FontError::CorruptTable {
            tag: SfntTag::GLYF,
            detail: "truncated compound component flags",
        })?;
        let comp_gid = cur.read_u16().ok_or(FontError::CorruptTable {
            tag: SfntTag::GLYF,
            detail: "truncated compound component glyphIndex",
        })?;

        let (arg1, arg2) = if (flags & ARGS_ARE_XY_VALUES) != 0 {
            if (flags & ARG_1_AND_2_ARE_WORDS) != 0 {
                let x = cur.read_i16().ok_or(FontError::CorruptTable {
                    tag: SfntTag::GLYF,
                    detail: "truncated compound i16 arg1",
                })? as i32;
                let y = cur.read_i16().ok_or(FontError::CorruptTable {
                    tag: SfntTag::GLYF,
                    detail: "truncated compound i16 arg2",
                })? as i32;
                (x, y)
            } else {
                let x = cur.read_i8().ok_or(FontError::CorruptTable {
                    tag: SfntTag::GLYF,
                    detail: "truncated compound i8 arg1",
                })? as i32;
                let y = cur.read_i8().ok_or(FontError::CorruptTable {
                    tag: SfntTag::GLYF,
                    detail: "truncated compound i8 arg2",
                })? as i32;
                (x, y)
            }
        } else if (flags & ARG_1_AND_2_ARE_WORDS) != 0 {
            let p1 = cur.read_u16().ok_or(FontError::CorruptTable {
                tag: SfntTag::GLYF,
                detail: "truncated compound u16 point index 1",
            })? as i32;
            let p2 = cur.read_u16().ok_or(FontError::CorruptTable {
                tag: SfntTag::GLYF,
                detail: "truncated compound u16 point index 2",
            })? as i32;
            (p1, p2)
        } else {
            let p1 = cur.read_u8().ok_or(FontError::CorruptTable {
                tag: SfntTag::GLYF,
                detail: "truncated compound u8 point index 1",
            })? as i32;
            let p2 = cur.read_u8().ok_or(FontError::CorruptTable {
                tag: SfntTag::GLYF,
                detail: "truncated compound u8 point index 2",
            })? as i32;
            (p1, p2)
        };

        let mut linear = ComponentTransform::IDENTITY;
        if (flags & WE_HAVE_A_SCALE) != 0 {
            let s = cur.read_f2dot14().ok_or(FontError::CorruptTable {
                tag: SfntTag::GLYF,
                detail: "truncated compound scale",
            })? as i32;
            linear.a_q14 = s;
            linear.d_q14 = s;
        } else if (flags & WE_HAVE_AN_XY_SCALE) != 0 {
            linear.a_q14 = cur.read_f2dot14().ok_or(FontError::CorruptTable {
                tag: SfntTag::GLYF,
                detail: "truncated compound x scale",
            })? as i32;
            linear.d_q14 = cur.read_f2dot14().ok_or(FontError::CorruptTable {
                tag: SfntTag::GLYF,
                detail: "truncated compound y scale",
            })? as i32;
        } else if (flags & WE_HAVE_A_TWO_BY_TWO) != 0 {
            linear.a_q14 = cur.read_f2dot14().ok_or(FontError::CorruptTable {
                tag: SfntTag::GLYF,
                detail: "truncated compound 2x2 a",
            })? as i32;
            linear.b_q14 = cur.read_f2dot14().ok_or(FontError::CorruptTable {
                tag: SfntTag::GLYF,
                detail: "truncated compound 2x2 b",
            })? as i32;
            linear.c_q14 = cur.read_f2dot14().ok_or(FontError::CorruptTable {
                tag: SfntTag::GLYF,
                detail: "truncated compound 2x2 c",
            })? as i32;
            linear.d_q14 = cur.read_f2dot14().ok_or(FontError::CorruptTable {
                tag: SfntTag::GLYF,
                detail: "truncated compound 2x2 d",
            })? as i32;
        }

        specs.push(CompoundComponentSpec {
            flags,
            comp_gid,
            arg1,
            arg2,
            linear,
        });

        if (flags & MORE_COMPONENTS) == 0 {
            break;
        }
    }

    let comp_deltas = var_ctx.and_then(|v| {
        if v.has_active_variation() {
            v.gvar.compute_compound_glyph_deltas(
                v.gvar_raw,
                glyph_id,
                v.norm_coords_q14,
                specs.len(),
            )
        } else {
            None
        }
    });

    let mut accum_points: Vec<DesignPoint> = Vec::new();
    let mut accum_flags: Vec<u8> = Vec::new();
    let mut accum_end_pts: Vec<usize> = Vec::new();
    let mut use_my_metrics_override: Option<PhantomHorizontalMetrics> = None;

    for (comp_idx, spec) in specs.iter().enumerate() {
        let child = decode_raw_glyph(
            glyf,
            loca,
            num_glyphs,
            spec.comp_gid,
            var_ctx,
            limits,
            depth + 1,
        )?;

        if accum_points.len().saturating_add(child.points.len()) > limits.max_points {
            return Err(FontError::CorruptTable {
                tag: SfntTag::GLYF,
                detail: "compound glyph point count exceeds safety cap",
            });
        }
        if accum_end_pts.len().saturating_add(child.end_pts.len()) > limits.max_contours {
            return Err(FontError::CorruptTable {
                tag: SfntTag::GLYF,
                detail: "compound glyph contour count exceeds safety cap",
            });
        }

        let (tx, ty) = if (spec.flags & ARGS_ARE_XY_VALUES) != 0 {
            let mut dx = spec.arg1;
            let mut dy = spec.arg2;
            if (spec.flags & SCALED_COMPONENT_OFFSET) != 0
                && (spec.flags & UNSCALED_COMPONENT_OFFSET) == 0
            {
                let scaled = spec.linear.apply_linear(DesignPoint::new(dx, dy));
                dx = scaled.x;
                dy = scaled.y;
            }
            if let Some(cd) = &comp_deltas {
                if let (Some(&ddx), Some(&ddy)) =
                    (cd.comp_dx.get(comp_idx), cd.comp_dy.get(comp_idx))
                {
                    dx = dx.saturating_add(ddx);
                    dy = dy.saturating_add(ddy);
                }
            }
            (dx, dy)
        } else {
            let parent_idx = spec.arg1.max(0) as usize;
            let child_idx = spec.arg2.max(0) as usize;
            if let (Some(&parent_pt), Some(&child_pt)) =
                (accum_points.get(parent_idx), child.points.get(child_idx))
            {
                let transformed_child = spec.linear.apply_linear(child_pt);
                (
                    parent_pt.x.saturating_sub(transformed_child.x),
                    parent_pt.y.saturating_sub(transformed_child.y),
                )
            } else {
                (0, 0)
            }
        };

        let xf = ComponentTransform {
            dx: tx,
            dy: ty,
            ..spec.linear
        };

        let base_pt_offset = accum_points.len();
        for &pt in &child.points {
            accum_points.push(xf.apply(pt));
        }
        accum_flags.extend_from_slice(&child.flags);
        for &ep in &child.end_pts {
            accum_end_pts.push(ep.saturating_add(base_pt_offset));
        }

        if (spec.flags & USE_MY_METRICS) != 0 && use_my_metrics_override.is_none() {
            if let Some(child_umm) = child.use_my_metrics_override {
                use_my_metrics_override = Some(child_umm);
            } else {
                let child_adv = child.phantoms[1]
                    .x
                    .saturating_sub(child.phantoms[0].x)
                    .max(0);
                let child_lsb = child
                    .points
                    .iter()
                    .map(|p| p.x)
                    .min()
                    .unwrap_or(child.base_lsb.saturating_sub(child.phantom0_dx));
                use_my_metrics_override = Some(PhantomHorizontalMetrics {
                    advance_width: child_adv,
                    lsb: child_lsb,
                });
            }
        }
    }

    let (mut phantoms, base_lsb) = initial_phantoms(x_min, y_max, glyph_id, var_ctx);
    let mut phantom0_dx = 0i32;

    if let Some(cd) = comp_deltas {
        phantom0_dx = cd.phantom_dx[0];
        if phantom0_dx != 0 {
            for pt in &mut accum_points {
                pt.x = pt.x.saturating_sub(phantom0_dx);
            }
        }
        for (p, pt) in phantoms.iter_mut().enumerate() {
            pt.x = pt.x.saturating_add(cd.phantom_dx[p]);
            pt.y = pt.y.saturating_add(cd.phantom_dy[p]);
        }
    }

    Ok(RawDecodedGlyph {
        points: accum_points,
        flags: accum_flags,
        end_pts: accum_end_pts,
        is_compound: true,
        phantoms,
        base_lsb,
        phantom0_dx,
        use_my_metrics_override,
    })
}

fn emit_truetype_contour(pts: &[DesignPoint], flags: &[u8], out: &mut DesignGlyphOutline) {
    let n = pts.len();
    if n == 0 {
        return;
    }
    let pt_at = |i: usize| -> (DesignPoint, bool) {
        let on = (flags[i] & ON_CURVE_POINT) != 0;
        (pts[i], on)
    };

    let (p0, on0) = pt_at(0);
    let (p_last, on_last) = pt_at(n - 1);

    let (start_pt, first_idx) = if on0 {
        (p0, 1usize)
    } else if on_last {
        (p_last, 0usize)
    } else {
        (p_last.midpoint(p0), 0usize)
    };

    out.contour_count = out.contour_count.saturating_add(1);
    out.commands.push(DesignOutlineCmd::MoveTo(start_pt));

    let mut pending_ctrl: Option<DesignPoint> = None;
    for idx in first_idx..n {
        let (pt, on) = pt_at(idx);
        match (pending_ctrl, on) {
            (None, true) => {
                out.commands.push(DesignOutlineCmd::LineTo(pt));
            }
            (None, false) => {
                pending_ctrl = Some(pt);
            }
            (Some(ctrl), true) => {
                out.commands.push(DesignOutlineCmd::QuadTo(ctrl, pt));
                pending_ctrl = None;
            }
            (Some(ctrl), false) => {
                let implied = ctrl.midpoint(pt);
                out.commands.push(DesignOutlineCmd::QuadTo(ctrl, implied));
                pending_ctrl = Some(pt);
            }
        }
    }

    if let Some(ctrl) = pending_ctrl {
        out.commands.push(DesignOutlineCmd::QuadTo(ctrl, start_pt));
    }
    out.commands.push(DesignOutlineCmd::Close);
}
