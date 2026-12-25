#![forbid(unsafe_code)]

use crate::outline::{DesignGlyphOutline, DesignOutlineCmd, DesignPoint};
use crate::sfnt::{be_i16_at, be_u16_at, be_u32_at, BinaryCursor, FontError, SfntTag};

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

const MAX_COMPOUND_DEPTH: u8 = 16;

/// Enumerates `LocaFormat` variants for `truetype`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocaFormat {
    ShortOffsets,
    LongOffsets,
}

/// Represents `LocaTable` (loca table) in `truetype`.
#[derive(Debug, Clone)]
pub struct LocaTable {
    offsets: Vec<u32>,
}

impl LocaTable {
    /// Executes `parse` on `LocaTable`.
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

    /// Executes `glyph_range` on `LocaTable`.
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
    fn apply(self, p: DesignPoint) -> DesignPoint {
        let x = p.x as i64;
        let y = p.y as i64;
        let nx = ((x * (self.a_q14 as i64) + y * (self.c_q14 as i64) + 8_192) >> 14) as i32;
        let ny = ((x * (self.b_q14 as i64) + y * (self.d_q14 as i64) + 8_192) >> 14) as i32;
        DesignPoint {
            x: nx.saturating_add(self.dx),
            y: ny.saturating_add(self.dy),
        }
    }

    #[inline]
    fn compose(self, outer: Self) -> Self {
        let mul14 = |u: i32, v: i32| -> i32 { (((u as i64) * (v as i64) + 8_192) >> 14) as i32 };
        let shifted = outer.apply(DesignPoint::new(self.dx, self.dy));
        Self {
            a_q14: mul14(outer.a_q14, self.a_q14).saturating_add(mul14(outer.c_q14, self.b_q14)),
            b_q14: mul14(outer.b_q14, self.a_q14).saturating_add(mul14(outer.d_q14, self.b_q14)),
            c_q14: mul14(outer.a_q14, self.c_q14).saturating_add(mul14(outer.c_q14, self.d_q14)),
            d_q14: mul14(outer.b_q14, self.c_q14).saturating_add(mul14(outer.d_q14, self.d_q14)),
            dx: shifted.x,
            dy: shifted.y,
        }
    }
}

/// Computes or performs `decode_truetype_glyph` in `truetype`.
pub fn decode_truetype_glyph(
    glyf: &[u8],
    loca: &LocaTable,
    num_glyphs: u16,
    glyph_id: u16,
) -> Result<DesignGlyphOutline, FontError> {
    if glyph_id >= num_glyphs {
        return Err(FontError::GlyphOutOfRange {
            glyph_id,
            num_glyphs,
        });
    }
    let mut out = DesignGlyphOutline::empty(glyph_id);
    decode_glyph_into(
        glyf,
        loca,
        num_glyphs,
        glyph_id,
        ComponentTransform::IDENTITY,
        0,
        &mut out,
    )?;
    out.recompute_control_bounds();
    Ok(out)
}

fn decode_glyph_into(
    glyf: &[u8],
    loca: &LocaTable,
    num_glyphs: u16,
    glyph_id: u16,
    transform: ComponentTransform,
    depth: u8,
    out: &mut DesignGlyphOutline,
) -> Result<(), FontError> {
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
        None => return Ok(()),
    };
    if start == end {
        return Ok(());
    }
    let slice = glyf.get(start..end).ok_or(FontError::CorruptTable {
        tag: SfntTag::GLYF,
        detail: "glyph slice out of bounds",
    })?;
    if slice.len() < 10 {
        return Ok(());
    }
    let num_contours = be_i16_at(slice, 0).unwrap_or(0);
    if num_contours == 0 {
        return Ok(());
    }
    if num_contours > 0 {
        decode_simple_glyph(slice, num_contours as usize, transform, out)
    } else {
        out.is_compound = true;
        decode_compound_glyph(glyf, loca, num_glyphs, slice, transform, depth, out)
    }
}

fn decode_simple_glyph(
    slice: &[u8],
    num_contours: usize,
    transform: ComponentTransform,
    out: &mut DesignGlyphOutline,
) -> Result<(), FontError> {
    let mut cur = BinaryCursor::at(slice, 10).ok_or(FontError::CorruptTable {
        tag: SfntTag::GLYF,
        detail: "simple glyph header truncated",
    })?;
    if cur.remaining() < num_contours * 2 + 2 {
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
        None => return Ok(()),
    };
    if total_points > 32_768 {
        return Err(FontError::CorruptTable {
            tag: SfntTag::GLYF,
            detail: "simple glyph point count exceeds 32768",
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
                cur_x += dx;
            } else {
                cur_x -= dx;
            }
        } else if (f & X_IS_SAME_OR_POSITIVE_X_SHORT_VECTOR) == 0 {
            let dx = cur.read_i16().ok_or(FontError::CorruptTable {
                tag: SfntTag::GLYF,
                detail: "truncated i16 X coordinate",
            })? as i32;
            cur_x += dx;
        }
        xs.push(cur_x);
    }

    let mut ys = Vec::with_capacity(total_points);
    let mut cur_y: i32 = 0;
    for &f in &flags {
        if (f & Y_SHORT_VECTOR) != 0 {
            let dy = cur.read_u8().ok_or(FontError::CorruptTable {
                tag: SfntTag::GLYF,
                detail: "truncated short Y coordinate",
            })? as i32;
            if (f & Y_IS_SAME_OR_POSITIVE_Y_SHORT_VECTOR) != 0 {
                cur_y += dy;
            } else {
                cur_y -= dy;
            }
        } else if (f & Y_IS_SAME_OR_POSITIVE_Y_SHORT_VECTOR) == 0 {
            let dy = cur.read_i16().ok_or(FontError::CorruptTable {
                tag: SfntTag::GLYF,
                detail: "truncated i16 Y coordinate",
            })? as i32;
            cur_y += dy;
        }
        ys.push(cur_y);
    }

    let mut contour_start = 0usize;
    for &contour_end in &end_pts {
        if contour_end >= contour_start {
            emit_truetype_contour(
                &xs[contour_start..=contour_end],
                &ys[contour_start..=contour_end],
                &flags[contour_start..=contour_end],
                transform,
                out,
            );
        }
        contour_start = contour_end + 1;
    }

    Ok(())
}

fn emit_truetype_contour(
    xs: &[i32],
    ys: &[i32],
    flags: &[u8],
    transform: ComponentTransform,
    out: &mut DesignGlyphOutline,
) {
    let n = xs.len();
    if n == 0 {
        return;
    }
    let pt_at = |i: usize| -> (DesignPoint, bool) {
        let p = transform.apply(DesignPoint::new(xs[i], ys[i]));
        let on = (flags[i] & ON_CURVE_POINT) != 0;
        (p, on)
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

fn decode_compound_glyph(
    glyf: &[u8],
    loca: &LocaTable,
    num_glyphs: u16,
    slice: &[u8],
    outer_transform: ComponentTransform,
    depth: u8,
    out: &mut DesignGlyphOutline,
) -> Result<(), FontError> {
    let mut cur = BinaryCursor::at(slice, 10).ok_or(FontError::CorruptTable {
        tag: SfntTag::GLYF,
        detail: "compound glyph header truncated",
    })?;

    let mut guard = 0usize;
    loop {
        guard += 1;
        if guard > 256 {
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

        let (dx, dy) = if (flags & ARGS_ARE_XY_VALUES) != 0 {
            if (flags & ARG_1_AND_2_ARE_WORDS) != 0 {
                let x = cur.read_i16().unwrap_or(0) as i32;
                let y = cur.read_i16().unwrap_or(0) as i32;
                (x, y)
            } else {
                let x = cur.read_i8().unwrap_or(0) as i32;
                let y = cur.read_i8().unwrap_or(0) as i32;
                (x, y)
            }
        } else {
            if (flags & ARG_1_AND_2_ARE_WORDS) != 0 {
                let _ = cur.read_u16();
                let _ = cur.read_u16();
            } else {
                let _ = cur.read_u8();
                let _ = cur.read_u8();
            }
            (0, 0)
        };

        let mut local = ComponentTransform {
            dx,
            dy,
            ..ComponentTransform::IDENTITY
        };

        if (flags & WE_HAVE_A_SCALE) != 0 {
            let s = cur.read_f2dot14().ok_or(FontError::CorruptTable {
                tag: SfntTag::GLYF,
                detail: "truncated compound scale",
            })? as i32;
            local.a_q14 = s;
            local.d_q14 = s;
        } else if (flags & WE_HAVE_AN_XY_SCALE) != 0 {
            local.a_q14 = cur.read_f2dot14().unwrap_or(16_384) as i32;
            local.d_q14 = cur.read_f2dot14().unwrap_or(16_384) as i32;
        } else if (flags & WE_HAVE_A_TWO_BY_TWO) != 0 {
            local.a_q14 = cur.read_f2dot14().unwrap_or(16_384) as i32;
            local.b_q14 = cur.read_f2dot14().unwrap_or(0) as i32;
            local.c_q14 = cur.read_f2dot14().unwrap_or(0) as i32;
            local.d_q14 = cur.read_f2dot14().unwrap_or(16_384) as i32;
        }

        let composed = local.compose(outer_transform);
        decode_glyph_into(glyf, loca, num_glyphs, comp_gid, composed, depth + 1, out)?;

        if (flags & MORE_COMPONENTS) == 0 {
            break;
        }
    }

    Ok(())
}
