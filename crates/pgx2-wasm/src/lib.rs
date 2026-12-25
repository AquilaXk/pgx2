#![cfg_attr(not(target_arch = "wasm32"), forbid(unsafe_code))]

//! WebAssembly `cdylib` C-ABI exports, multi-session document runtime, and `PGXW`
//! incremental Canvas2D command buffer encoder/decoder for `pgx2`.

/// Submodule `session`.
pub mod session;
#[cfg(target_arch = "wasm32")]
mod wasm_abi;

pub use session::{
    verify_pages_bytes, CaretRect, WasmDocSession, WasmSessionError, WasmSessionStore,
    MAX_WASM_DOCUMENT_BYTES,
};

use pgx2::pgx2_contracts::{fnv1a64_fingerprint, SecurityBudget};
use pgx2::pgx2_raster::{compute_page_tile_digests, IntRectPx, TileDirtyBitmask64, TILE_SIZE_PX};
use pgx2::{Dpi, Editor, PagePrimitive, PageScene, Utf16Offset};
use std::fmt;

/// 4-byte binary magic prefix for compiled Canvas2D / WebGPU command streams.
pub const PGXW_MAGIC: [u8; 4] = *b"PGXW";
/// Constant `PGXW_STREAM_VERSION` (PGXW STREAM VERSION).
pub const PGXW_STREAM_VERSION: u16 = 1;

/// Enumerates `WasmOpCode` variants for `pgx2-wasm`.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WasmOpCode {
    BeginFrame = 0x01,
    SetScissorTile = 0x02,
    ClearRectRgba = 0x03,
    FillRectRgba = 0x04,
    StrokeLineRgba = 0x05,
    DrawTextRunUtf8 = 0x06,
    DrawSvgFragmentUtf8 = 0x07,
    EndFrameChecksum64 = 0x7F,
}

/// Enumerates `WasmDrawCommand` variants for `pgx2-wasm`.
#[derive(Debug, Clone, PartialEq)]
pub enum WasmDrawCommand {
    BeginFrame {
        page_index: u32,
        width_px: u32,
        height_px: u32,
        incremental: bool,
    },
    SetScissorTile {
        tile_index: u32,
        x0: i32,
        y0: i32,
        x1: i32,
        y1: i32,
    },
    ClearRectRgba {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        rgba: u32,
    },
    FillRectRgba {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        rgba: u32,
    },
    StrokeLineRgba {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        width: f32,
        rgba: u32,
    },
    DrawTextRunUtf8 {
        x: f32,
        baseline_y: f32,
        font_px: f32,
        bold: bool,
        italic: bool,
        rgba: u32,
        text: String,
    },
    DrawSvgFragmentUtf8 {
        x: f32,
        y: f32,
        svg: String,
    },
    EndFrameChecksum64 {
        fnv1a64: u64,
    },
}

/// Enumerates `WasmStreamError` variants for `pgx2-wasm`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WasmStreamError {
    InvalidMagic,
    UnsupportedVersion(u16),
    UnexpectedEof,
    UnknownOpCode(u8),
    Utf8Fault,
    ChecksumMismatch { expected: u64, actual: u64 },
    RpcProtocolFault(&'static str),
}

impl fmt::Display for WasmStreamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self)
    }
}

impl std::error::Error for WasmStreamError {}

/// Represents `WasmReplayStats` (wasm replay stats) in `pgx2-wasm`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WasmReplayStats {
    pub page_index: u32,
    pub width_px: u32,
    pub height_px: u32,
    pub incremental: bool,
    pub op_count: usize,
    pub scissor_tiles: usize,
    pub text_runs: usize,
    pub vector_ops: usize,
    pub checksum_fnv1a64: u64,
}

/// Represents `WasmCompiledFrame` (wasm compiled frame) in `pgx2-wasm`.
#[derive(Debug, Clone)]
pub struct WasmCompiledFrame {
    pub bytes: Vec<u8>,
    pub op_count: usize,
    pub dirty_tiles_encoded: usize,
    pub total_tiles: usize,
    pub checksum_fnv1a64: u64,
}

fn parse_hex_rgba_u32(hex: &str, default_rgba: u32) -> u32 {
    let clean = hex.trim().trim_start_matches('#');
    if clean.len() == 6 {
        if let Ok(rgb) = u32::from_str_radix(clean, 16) {
            return (rgb << 8) | 0xFF;
        }
    } else if clean.len() == 8 {
        if let Ok(rgba) = u32::from_str_radix(clean, 16) {
            return rgba;
        }
    }
    default_rgba
}

fn push_f32(buf: &mut Vec<u8>, v: f32) {
    buf.extend_from_slice(&v.to_le_bytes());
}

fn read_u32(buf: &[u8], pos: &mut usize) -> Result<u32, WasmStreamError> {
    let end = pos.checked_add(4).ok_or(WasmStreamError::UnexpectedEof)?;
    if end > buf.len() {
        return Err(WasmStreamError::UnexpectedEof);
    }
    let v = u32::from_le_bytes([buf[*pos], buf[*pos + 1], buf[*pos + 2], buf[*pos + 3]]);
    *pos = end;
    Ok(v)
}

fn read_i32(buf: &[u8], pos: &mut usize) -> Result<i32, WasmStreamError> {
    Ok(read_u32(buf, pos)? as i32)
}

fn read_f32(buf: &[u8], pos: &mut usize) -> Result<f32, WasmStreamError> {
    Ok(f32::from_bits(read_u32(buf, pos)?))
}

fn read_str(buf: &[u8], pos: &mut usize) -> Result<String, WasmStreamError> {
    let len = read_u32(buf, pos)? as usize;
    let end = pos.checked_add(len).ok_or(WasmStreamError::UnexpectedEof)?;
    if end > buf.len() {
        return Err(WasmStreamError::UnexpectedEof);
    }
    let s = std::str::from_utf8(&buf[*pos..end]).map_err(|_| WasmStreamError::Utf8Fault)?;
    *pos = end;
    Ok(s.to_string())
}

/// Computes or performs `encode_wasm_commands` in `pgx2-wasm`.
pub fn encode_wasm_commands(
    page_index: u32,
    width_px: u32,
    height_px: u32,
    incremental: bool,
    ops: &[WasmDrawCommand],
) -> (Vec<u8>, u64) {
    let mut out = Vec::with_capacity(64 + ops.len() * 36);
    out.extend_from_slice(&PGXW_MAGIC);
    out.extend_from_slice(&PGXW_STREAM_VERSION.to_le_bytes());
    let flags: u16 = if incremental { 1 } else { 0 };
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&page_index.to_le_bytes());
    out.extend_from_slice(&width_px.to_le_bytes());
    out.extend_from_slice(&height_px.to_le_bytes());
    let total_ops = (ops.len() + 2) as u32;
    out.extend_from_slice(&total_ops.to_le_bytes());

    out.push(WasmOpCode::BeginFrame as u8);
    out.extend_from_slice(&page_index.to_le_bytes());
    out.extend_from_slice(&width_px.to_le_bytes());
    out.extend_from_slice(&height_px.to_le_bytes());
    out.push(u8::from(incremental));

    for cmd in ops {
        match cmd {
            WasmDrawCommand::BeginFrame { .. } | WasmDrawCommand::EndFrameChecksum64 { .. } => {}
            WasmDrawCommand::SetScissorTile {
                tile_index,
                x0,
                y0,
                x1,
                y1,
            } => {
                out.push(WasmOpCode::SetScissorTile as u8);
                out.extend_from_slice(&tile_index.to_le_bytes());
                out.extend_from_slice(&x0.to_le_bytes());
                out.extend_from_slice(&y0.to_le_bytes());
                out.extend_from_slice(&x1.to_le_bytes());
                out.extend_from_slice(&y1.to_le_bytes());
            }
            WasmDrawCommand::ClearRectRgba { x, y, w, h, rgba } => {
                out.push(WasmOpCode::ClearRectRgba as u8);
                push_f32(&mut out, *x);
                push_f32(&mut out, *y);
                push_f32(&mut out, *w);
                push_f32(&mut out, *h);
                out.extend_from_slice(&rgba.to_le_bytes());
            }
            WasmDrawCommand::FillRectRgba {
                x,
                y,
                w,
                h,
                radius,
                rgba,
            } => {
                out.push(WasmOpCode::FillRectRgba as u8);
                push_f32(&mut out, *x);
                push_f32(&mut out, *y);
                push_f32(&mut out, *w);
                push_f32(&mut out, *h);
                push_f32(&mut out, *radius);
                out.extend_from_slice(&rgba.to_le_bytes());
            }
            WasmDrawCommand::StrokeLineRgba {
                x0,
                y0,
                x1,
                y1,
                width,
                rgba,
            } => {
                out.push(WasmOpCode::StrokeLineRgba as u8);
                push_f32(&mut out, *x0);
                push_f32(&mut out, *y0);
                push_f32(&mut out, *x1);
                push_f32(&mut out, *y1);
                push_f32(&mut out, *width);
                out.extend_from_slice(&rgba.to_le_bytes());
            }
            WasmDrawCommand::DrawTextRunUtf8 {
                x,
                baseline_y,
                font_px,
                bold,
                italic,
                rgba,
                text,
            } => {
                out.push(WasmOpCode::DrawTextRunUtf8 as u8);
                push_f32(&mut out, *x);
                push_f32(&mut out, *baseline_y);
                push_f32(&mut out, *font_px);
                let style_bits = u8::from(*bold) | (u8::from(*italic) << 1);
                out.push(style_bits);
                out.extend_from_slice(&rgba.to_le_bytes());
                let tb = text.as_bytes();
                out.extend_from_slice(&(tb.len() as u32).to_le_bytes());
                out.extend_from_slice(tb);
            }
            WasmDrawCommand::DrawSvgFragmentUtf8 { x, y, svg } => {
                out.push(WasmOpCode::DrawSvgFragmentUtf8 as u8);
                push_f32(&mut out, *x);
                push_f32(&mut out, *y);
                let sb = svg.as_bytes();
                out.extend_from_slice(&(sb.len() as u32).to_le_bytes());
                out.extend_from_slice(sb);
            }
        }
    }

    let checksum = fnv1a64_fingerprint(&out);
    out.push(WasmOpCode::EndFrameChecksum64 as u8);
    out.extend_from_slice(&checksum.to_le_bytes());
    (out, checksum)
}

/// Computes or performs `decode_wasm_command_stream` in `pgx2-wasm`.
pub fn decode_wasm_command_stream(bytes: &[u8]) -> Result<Vec<WasmDrawCommand>, WasmStreamError> {
    if bytes.len() < 33 || bytes[..4] != PGXW_MAGIC {
        return Err(WasmStreamError::InvalidMagic);
    }
    let ver = u16::from_le_bytes([bytes[4], bytes[5]]);
    if ver != PGXW_STREAM_VERSION {
        return Err(WasmStreamError::UnsupportedVersion(ver));
    }
    let mut pos = 24usize;
    let mut cmds = Vec::new();
    while pos < bytes.len() {
        let op_pos = pos;
        let op = bytes[pos];
        pos += 1;
        match op {
            x if x == WasmOpCode::BeginFrame as u8 => {
                let page_index = read_u32(bytes, &mut pos)?;
                let width_px = read_u32(bytes, &mut pos)?;
                let height_px = read_u32(bytes, &mut pos)?;
                if pos >= bytes.len() {
                    return Err(WasmStreamError::UnexpectedEof);
                }
                let incremental = bytes[pos] != 0;
                pos += 1;
                cmds.push(WasmDrawCommand::BeginFrame {
                    page_index,
                    width_px,
                    height_px,
                    incremental,
                });
            }
            x if x == WasmOpCode::SetScissorTile as u8 => {
                let tile_index = read_u32(bytes, &mut pos)?;
                let x0 = read_i32(bytes, &mut pos)?;
                let y0 = read_i32(bytes, &mut pos)?;
                let x1 = read_i32(bytes, &mut pos)?;
                let y1 = read_i32(bytes, &mut pos)?;
                cmds.push(WasmDrawCommand::SetScissorTile {
                    tile_index,
                    x0,
                    y0,
                    x1,
                    y1,
                });
            }
            x if x == WasmOpCode::ClearRectRgba as u8 => {
                let x = read_f32(bytes, &mut pos)?;
                let y = read_f32(bytes, &mut pos)?;
                let w = read_f32(bytes, &mut pos)?;
                let h = read_f32(bytes, &mut pos)?;
                let rgba = read_u32(bytes, &mut pos)?;
                cmds.push(WasmDrawCommand::ClearRectRgba { x, y, w, h, rgba });
            }
            x if x == WasmOpCode::FillRectRgba as u8 => {
                let x = read_f32(bytes, &mut pos)?;
                let y = read_f32(bytes, &mut pos)?;
                let w = read_f32(bytes, &mut pos)?;
                let h = read_f32(bytes, &mut pos)?;
                let radius = read_f32(bytes, &mut pos)?;
                let rgba = read_u32(bytes, &mut pos)?;
                cmds.push(WasmDrawCommand::FillRectRgba {
                    x,
                    y,
                    w,
                    h,
                    radius,
                    rgba,
                });
            }
            x if x == WasmOpCode::StrokeLineRgba as u8 => {
                let x0 = read_f32(bytes, &mut pos)?;
                let y0 = read_f32(bytes, &mut pos)?;
                let x1 = read_f32(bytes, &mut pos)?;
                let y1 = read_f32(bytes, &mut pos)?;
                let width = read_f32(bytes, &mut pos)?;
                let rgba = read_u32(bytes, &mut pos)?;
                cmds.push(WasmDrawCommand::StrokeLineRgba {
                    x0,
                    y0,
                    x1,
                    y1,
                    width,
                    rgba,
                });
            }
            x if x == WasmOpCode::DrawTextRunUtf8 as u8 => {
                let x = read_f32(bytes, &mut pos)?;
                let baseline_y = read_f32(bytes, &mut pos)?;
                let font_px = read_f32(bytes, &mut pos)?;
                if pos >= bytes.len() {
                    return Err(WasmStreamError::UnexpectedEof);
                }
                let sb = bytes[pos];
                pos += 1;
                let rgba = read_u32(bytes, &mut pos)?;
                let text = read_str(bytes, &mut pos)?;
                cmds.push(WasmDrawCommand::DrawTextRunUtf8 {
                    x,
                    baseline_y,
                    font_px,
                    bold: (sb & 1) != 0,
                    italic: (sb & 2) != 0,
                    rgba,
                    text,
                });
            }
            x if x == WasmOpCode::DrawSvgFragmentUtf8 as u8 => {
                let x = read_f32(bytes, &mut pos)?;
                let y = read_f32(bytes, &mut pos)?;
                let svg = read_str(bytes, &mut pos)?;
                cmds.push(WasmDrawCommand::DrawSvgFragmentUtf8 { x, y, svg });
            }
            x if x == WasmOpCode::EndFrameChecksum64 as u8 => {
                if pos + 8 != bytes.len() {
                    return Err(WasmStreamError::UnexpectedEof);
                }
                let expected = u64::from_le_bytes([
                    bytes[pos],
                    bytes[pos + 1],
                    bytes[pos + 2],
                    bytes[pos + 3],
                    bytes[pos + 4],
                    bytes[pos + 5],
                    bytes[pos + 6],
                    bytes[pos + 7],
                ]);
                let actual = fnv1a64_fingerprint(&bytes[..op_pos]);
                if expected != actual {
                    return Err(WasmStreamError::ChecksumMismatch { expected, actual });
                }
                cmds.push(WasmDrawCommand::EndFrameChecksum64 { fnv1a64: actual });
                break;
            }
            other => return Err(WasmStreamError::UnknownOpCode(other)),
        }
    }
    Ok(cmds)
}

/// Computes or performs `replay_wasm_command_stream` in `pgx2-wasm`.
pub fn replay_wasm_command_stream(bytes: &[u8]) -> Result<WasmReplayStats, WasmStreamError> {
    let cmds = decode_wasm_command_stream(bytes)?;
    let mut stats = WasmReplayStats {
        page_index: 0,
        width_px: 0,
        height_px: 0,
        incremental: false,
        op_count: cmds.len(),
        scissor_tiles: 0,
        text_runs: 0,
        vector_ops: 0,
        checksum_fnv1a64: 0,
    };
    for c in &cmds {
        match c {
            WasmDrawCommand::BeginFrame {
                page_index,
                width_px,
                height_px,
                incremental,
            } => {
                stats.page_index = *page_index;
                stats.width_px = *width_px;
                stats.height_px = *height_px;
                stats.incremental = *incremental;
            }
            WasmDrawCommand::SetScissorTile { .. } => stats.scissor_tiles += 1,
            WasmDrawCommand::DrawTextRunUtf8 { .. } => stats.text_runs += 1,
            WasmDrawCommand::ClearRectRgba { .. }
            | WasmDrawCommand::FillRectRgba { .. }
            | WasmDrawCommand::StrokeLineRgba { .. }
            | WasmDrawCommand::DrawSvgFragmentUtf8 { .. } => stats.vector_ops += 1,
            WasmDrawCommand::EndFrameChecksum64 { fnv1a64 } => stats.checksum_fnv1a64 = *fnv1a64,
        }
    }
    Ok(stats)
}

fn emit_page_commands_for_clip(
    page: &PageScene,
    dpi: u32,
    clips: Option<&[IntRectPx]>,
    ops: &mut Vec<WasmDrawCommand>,
) {
    let q26_to_px = (dpi.max(1) as f32) / (72.0 * 64.0);
    let bg_rgba = page
        .canvas_background_hex
        .as_deref()
        .map(|h| parse_hex_rgba_u32(h, 0xFFFF_FFFF))
        .unwrap_or(0xFFFF_FFFF);

    let overlaps = |x0: f32, y0: f32, x1: f32, y1: f32| -> bool {
        match clips {
            Some(rects) => rects.iter().any(|r| {
                x1 >= (r.x0 as f32) - 4.0
                    && x0 <= (r.x1 as f32) + 4.0
                    && y1 >= (r.y0 as f32) - 4.0
                    && y0 <= (r.y1 as f32) + 4.0
            }),
            None => true,
        }
    };

    if let Some(rects) = clips {
        for r in rects {
            ops.push(WasmDrawCommand::ClearRectRgba {
                x: r.x0 as f32,
                y: r.y0 as f32,
                w: (r.x1 - r.x0) as f32,
                h: (r.y1 - r.y0) as f32,
                rgba: bg_rgba,
            });
        }
    } else {
        let pw = ((page.width.0 as f32) * q26_to_px).ceil().max(1.0);
        let ph = ((page.height.0 as f32) * q26_to_px).ceil().max(1.0);
        ops.push(WasmDrawCommand::ClearRectRgba {
            x: 0.0,
            y: 0.0,
            w: pw,
            h: ph,
            rgba: bg_rgba,
        });
    }

    for prim in &page.primitives {
        match prim {
            PagePrimitive::CalloutBox {
                x,
                y,
                width,
                height,
            } => {
                let bx = (x.0 as f32) * q26_to_px;
                let by = (y.0 as f32) * q26_to_px;
                let bw = (width.0 as f32) * q26_to_px;
                let bh = (height.0 as f32) * q26_to_px;
                if overlaps(bx, by, bx + bw, by + bh) {
                    ops.push(WasmDrawCommand::FillRectRgba {
                        x: bx,
                        y: by,
                        w: bw,
                        h: bh,
                        radius: 4.0,
                        rgba: 0xF4F7_FBFF,
                    });
                }
            }
            PagePrimitive::ColumnRule { x, y_top, y_bottom } => {
                let rx = (x.0 as f32) * q26_to_px;
                let ry0 = (y_top.0 as f32) * q26_to_px;
                let ry1 = (y_bottom.0 as f32) * q26_to_px;
                if overlaps(rx - 2.0, ry0, rx + 2.0, ry1) {
                    ops.push(WasmDrawCommand::StrokeLineRgba {
                        x0: rx,
                        y0: ry0,
                        x1: rx,
                        y1: ry1,
                        width: 1.0,
                        rgba: 0xCBD5_E1FF,
                    });
                }
            }
            PagePrimitive::VectorChartBox {
                x,
                y,
                width,
                height,
                svg_group_pt,
                ..
            } => {
                let cx = (x.0 as f32) * q26_to_px;
                let cy = (y.0 as f32) * q26_to_px;
                let cw = (width.0 as f32) * q26_to_px;
                let ch = (height.0 as f32) * q26_to_px;
                if overlaps(cx, cy, cx + cw, cy + ch) {
                    ops.push(WasmDrawCommand::DrawSvgFragmentUtf8 {
                        x: cx,
                        y: cy,
                        svg: svg_group_pt.clone(),
                    });
                }
            }
            PagePrimitive::EquationBox {
                x,
                y,
                width,
                ascent,
                descent,
                svg_group_pt,
                ..
            } => {
                let ex = (x.0 as f32) * q26_to_px;
                let ey = (y.0 as f32) * q26_to_px;
                let ew = (width.0 as f32) * q26_to_px;
                let eh = ((ascent.0 + descent.0) as f32) * q26_to_px;
                if overlaps(ex, ey, ex + ew, ey + eh) {
                    ops.push(WasmDrawCommand::DrawSvgFragmentUtf8 {
                        x: ex,
                        y: ey,
                        svg: svg_group_pt.clone(),
                    });
                }
            }
            _ => {}
        }
    }

    for ln in &page.lines {
        let lx0 = (ln.x.0 as f32) * q26_to_px;
        let ly0 = (ln.y.0 as f32) * q26_to_px;
        let lx1 = ((ln.x.0 + ln.width.0.max(ln.target_width.0)) as f32) * q26_to_px;
        let ly1 = ((ln.y.0 + ln.height.0) as f32) * q26_to_px;
        if overlaps(lx0 - 16.0, ly0 - 4.0, lx1 + 8.0, ly1 + 4.0) && !ln.text.is_empty() {
            ops.push(WasmDrawCommand::DrawTextRunUtf8 {
                x: lx0,
                baseline_y: (ln.baseline_y.0 as f32) * q26_to_px,
                font_px: ((ln.font_size.0 as f32) * q26_to_px).max(6.0),
                bold: ln.bold,
                italic: ln.italic,
                rgba: parse_hex_rgba_u32(&ln.color_hex, 0x1F23_28FF),
                text: ln.text.clone(),
            });
        }
    }
}

/// Computes or performs `compile_full_page_wasm_commands` in `pgx2-wasm`.
pub fn compile_full_page_wasm_commands(page: &PageScene, dpi: u32) -> WasmCompiledFrame {
    let q26_to_px = (dpi.max(1) as f32) / (72.0 * 64.0);
    let w_px = (((page.width.0 as f32) * q26_to_px).ceil() as u32).max(1);
    let h_px = (((page.height.0 as f32) * q26_to_px).ceil() as u32).max(1);
    let tiles_x = w_px.div_ceil(TILE_SIZE_PX);
    let tiles_y = h_px.div_ceil(TILE_SIZE_PX);
    let total_tiles = (tiles_x as usize) * (tiles_y as usize);

    let mut ops = Vec::with_capacity(page.lines.len() + page.primitives.len() + 4);
    emit_page_commands_for_clip(page, dpi, None, &mut ops);
    let page_idx = page.page_number.saturating_sub(1) as u32;
    let (bytes, checksum) = encode_wasm_commands(page_idx, w_px, h_px, false, &ops);
    WasmCompiledFrame {
        bytes,
        op_count: ops.len() + 2,
        dirty_tiles_encoded: total_tiles,
        total_tiles,
        checksum_fnv1a64: checksum,
    }
}

/// Stateful `wasm32` viewport encoder emitting binary draw commands only for dirty `64x64` tiles.
pub struct WasmIncrementalViewport {
    tile_mask: Option<TileDirtyBitmask64>,
    dpi: u32,
}

impl WasmIncrementalViewport {
    /// Creates a new `WasmIncrementalViewport` instance.
    pub fn new(dpi: u32) -> Self {
        Self {
            tile_mask: None,
            dpi: dpi.max(1),
        }
    }

    /// Executes `compile_next_frame` on `WasmIncrementalViewport`.
    pub fn compile_next_frame(&mut self, page: &PageScene) -> WasmCompiledFrame {
        let q26_to_px = (self.dpi as f32) / (72.0 * 64.0);
        let w_px = (((page.width.0 as f32) * q26_to_px).ceil() as u32).max(1);
        let h_px = (((page.height.0 as f32) * q26_to_px).ceil() as u32).max(1);
        let page_idx = page.page_number.saturating_sub(1) as u32;

        let needs_init = match &self.tile_mask {
            Some(m) => m.canvas_width != w_px || m.canvas_height != h_px,
            None => true,
        };
        if needs_init {
            let mut mask = TileDirtyBitmask64::new_clean(w_px, h_px);
            let digests = compute_page_tile_digests(page, &mask, self.dpi);
            let _ = mask.update_digests_and_mark_changed(&digests);
            mask.clear_dirty();
            self.tile_mask = Some(mask);
            return compile_full_page_wasm_commands(page, self.dpi);
        }

        let Some(mask) = self.tile_mask.as_mut() else {
            return compile_full_page_wasm_commands(page, self.dpi);
        };
        let next_digests = compute_page_tile_digests(page, mask, self.dpi);
        let changed = mask.update_digests_and_mark_changed(&next_digests);
        let dirty_rects = mask.collect_dirty_tile_rects_tzcnt();
        mask.clear_dirty();

        let mut ops = Vec::with_capacity(changed * 2 + 8);
        let mut rect_union = Vec::with_capacity(dirty_rects.len());
        for (tile_idx, rect) in &dirty_rects {
            ops.push(WasmDrawCommand::SetScissorTile {
                tile_index: *tile_idx as u32,
                x0: rect.x0,
                y0: rect.y0,
                x1: rect.x1,
                y1: rect.y1,
            });
            rect_union.push(*rect);
        }
        if !rect_union.is_empty() {
            emit_page_commands_for_clip(page, self.dpi, Some(&rect_union), &mut ops);
        }
        let total_tiles = mask.total_tiles();
        let (bytes, checksum) = encode_wasm_commands(page_idx, w_px, h_px, true, &ops);
        WasmCompiledFrame {
            bytes,
            op_count: ops.len() + 2,
            dirty_tiles_encoded: changed,
            total_tiles,
            checksum_fnv1a64: checksum,
        }
    }
}

/// Packetized `wasm32` linear-memory binary RPC session (`Uint8Array -> Uint8Array`).
pub struct WasmRpcSession {
    editor: Option<Editor>,
    viewport: WasmIncrementalViewport,
}

impl Default for WasmRpcSession {
    fn default() -> Self {
        Self::new(96)
    }
}

impl WasmRpcSession {
    /// Creates a new `WasmRpcSession` instance.
    pub fn new(dpi: u32) -> Self {
        Self {
            editor: None,
            viewport: WasmIncrementalViewport::new(dpi),
        }
    }

    /// Executes `dispatch_packet` on `WasmRpcSession`.
    pub fn dispatch_packet(&mut self, req: &[u8]) -> Vec<u8> {
        if req.len() < 9 {
            return Self::pack_reply(1, 0, b"PGX2-WASM-RPC-TOO-SHORT");
        }
        let op = req[0];
        let req_id = u32::from_le_bytes([req[1], req[2], req[3], req[4]]);
        let plen = u32::from_le_bytes([req[5], req[6], req[7], req[8]]) as usize;
        if req.len() < 9usize.saturating_add(plen) {
            return Self::pack_reply(2, req_id, b"PGX2-WASM-RPC-TRUNCATED");
        }
        let payload = &req[9..9 + plen];
        let budget = SecurityBudget::strict_default();

        match op {
            0x01 => match Editor::open_bytes_with_budget(payload, &budget) {
                Ok(mut ed) => {
                    let json = ed.to_json_metadata().unwrap_or_else(|_| "{}".to_string());
                    self.editor = Some(ed);
                    self.viewport = WasmIncrementalViewport::new(self.viewport.dpi);
                    Self::pack_reply(0, req_id, json.as_bytes())
                }
                Err(d) => Self::pack_reply(3, req_id, d.code.as_bytes()),
            },
            0x02 => {
                if payload.len() < 8 {
                    return Self::pack_reply(2, req_id, b"PGX2-WASM-BAD-RANGE");
                }
                let s_u16 = u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]);
                let e_u16 = u32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]);
                let Ok(txt) = std::str::from_utf8(&payload[8..]) else {
                    return Self::pack_reply(2, req_id, b"PGX2-WASM-UTF8");
                };
                let Some(ed) = self.editor.as_mut() else {
                    return Self::pack_reply(4, req_id, b"PGX2-WASM-NO-DOC");
                };
                match ed.session.replace_text_utf16(
                    Utf16Offset(s_u16),
                    Utf16Offset(e_u16),
                    txt,
                    "wasm_rpc_edit",
                ) {
                    Ok(()) => Self::pack_reply(0, req_id, ed.session.snapshot().text.as_bytes()),
                    Err(e) => Self::pack_reply(5, req_id, e.to_string().as_bytes()),
                }
            }
            0x03 => {
                let Some(ed) = self.editor.as_mut() else {
                    return Self::pack_reply(4, req_id, b"PGX2-WASM-NO-DOC");
                };
                match ed.undo() {
                    Ok(_) => Self::pack_reply(0, req_id, ed.session.snapshot().text.as_bytes()),
                    Err(d) => Self::pack_reply(5, req_id, d.code.as_bytes()),
                }
            }
            0x04 => {
                let Some(ed) = self.editor.as_mut() else {
                    return Self::pack_reply(4, req_id, b"PGX2-WASM-NO-DOC");
                };
                match ed.redo() {
                    Ok(_) => Self::pack_reply(0, req_id, ed.session.snapshot().text.as_bytes()),
                    Err(d) => Self::pack_reply(5, req_id, d.code.as_bytes()),
                }
            }
            0x05 | 0x06 => {
                let page_idx = if payload.len() >= 4 {
                    u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]) as usize
                } else {
                    0
                };
                let Some(ed) = self.editor.as_mut() else {
                    return Self::pack_reply(4, req_id, b"PGX2-WASM-NO-DOC");
                };
                let Ok((scene, _)) = ed.layout(Dpi::Css96) else {
                    return Self::pack_reply(5, req_id, b"PGX2-WASM-LAYOUT-ERR");
                };
                let Some(page) = scene.pages.get(page_idx) else {
                    return Self::pack_reply(6, req_id, b"PGX2-WASM-PAGE-OOB");
                };
                let frame = if op == 0x05 {
                    compile_full_page_wasm_commands(page, self.viewport.dpi)
                } else {
                    self.viewport.compile_next_frame(page)
                };
                Self::pack_reply(0, req_id, &frame.bytes)
            }
            0x07 => {
                let Some(ed) = self.editor.as_mut() else {
                    return Self::pack_reply(4, req_id, b"PGX2-WASM-NO-DOC");
                };
                match ed.export_pdf_bytes(Some("WASM Export")) {
                    Ok((pdf, _, _)) => Self::pack_reply(0, req_id, &pdf),
                    Err(d) => Self::pack_reply(5, req_id, d.code.as_bytes()),
                }
            }
            0x09 => {
                let Some(ed) = self.editor.as_ref() else {
                    return Self::pack_reply(4, req_id, b"PGX2-WASM-NO-DOC");
                };
                match ed.save_pages_bytes() {
                    Ok(bytes) => Self::pack_reply(0, req_id, &bytes),
                    Err(d) => Self::pack_reply(5, req_id, d.code.as_bytes()),
                }
            }
            0x0A => {
                if payload.len() < 4 {
                    return Self::pack_reply(2, req_id, b"PGX2-WASM-FONT-SHORT");
                }
                let name_len =
                    u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]) as usize;
                if payload.len() < 4usize.saturating_add(name_len) {
                    return Self::pack_reply(2, req_id, b"PGX2-WASM-FONT-TRUNC");
                }
                let font_bytes = payload[4 + name_len..].to_vec();
                let Some(ed) = self.editor.take() else {
                    return Self::pack_reply(4, req_id, b"PGX2-WASM-NO-DOC");
                };
                match ed.with_font_bytes(font_bytes) {
                    Ok(updated) => {
                        self.editor = Some(updated);
                        Self::pack_reply(0, req_id, b"OK")
                    }
                    Err(d) => Self::pack_reply(5, req_id, d.code.as_bytes()),
                }
            }
            _ => Self::pack_reply(7, req_id, b"PGX2-WASM-UNKNOWN-OP"),
        }
    }

    /// Executes `build_request_packet` on `WasmRpcSession`.
    pub fn build_request_packet(op: u8, req_id: u32, payload: &[u8]) -> Vec<u8> {
        let mut pkt = Vec::with_capacity(9 + payload.len());
        pkt.push(op);
        pkt.extend_from_slice(&req_id.to_le_bytes());
        pkt.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        pkt.extend_from_slice(payload);
        pkt
    }

    /// Executes `unpack_reply_packet` on `WasmRpcSession`.
    pub fn unpack_reply_packet(reply: &[u8]) -> Result<(u8, u32, &[u8]), WasmStreamError> {
        if reply.len() < 9 {
            return Err(WasmStreamError::RpcProtocolFault("reply header < 9B"));
        }
        let status = reply[0];
        let req_id = u32::from_le_bytes([reply[1], reply[2], reply[3], reply[4]]);
        let plen = u32::from_le_bytes([reply[5], reply[6], reply[7], reply[8]]) as usize;
        if reply.len() < 9usize.saturating_add(plen) {
            return Err(WasmStreamError::RpcProtocolFault("reply truncated"));
        }
        Ok((status, req_id, &reply[9..9 + plen]))
    }

    fn pack_reply(status: u8, req_id: u32, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(9 + payload.len());
        out.push(status);
        out.extend_from_slice(&req_id.to_le_bytes());
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(payload);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pgx2::DocumentBuilder;

    #[test]
    fn wasm_command_stream_bijection_incremental_tile_pruning_and_rpc_roundtrip() {
        let mut builder = DocumentBuilder::a4_korean().heading1("WASM 커맨드 버퍼 검증");
        for i in 0..18 {
            builder = builder.paragraph(&format!(
                "{}번 문단: 64x64 증분 타일 커맨드 버퍼 인코딩 테스트.",
                i + 1
            ));
        }
        let mut ed = builder.build_editor().unwrap();
        let raw_pages = ed.flush_and_save_pages_bytes().unwrap();

        let mut rpc = WasmRpcSession::new(96);
        let open_req = WasmRpcSession::build_request_packet(0x01, 101, &raw_pages);
        let open_rep = rpc.dispatch_packet(&open_req);
        let (st0, id0, meta_b) = WasmRpcSession::unpack_reply_packet(&open_rep).unwrap();
        assert_eq!((st0, id0), (0, 101));
        assert!(std::str::from_utf8(meta_b).unwrap().contains("\"mode\""));

        let f1_req = WasmRpcSession::build_request_packet(0x06, 102, &0u32.to_le_bytes());
        let f1_rep = rpc.dispatch_packet(&f1_req);
        let (st1, _, cmd1_bytes) = WasmRpcSession::unpack_reply_packet(&f1_rep).unwrap();
        assert_eq!(st1, 0);
        let stats1 = replay_wasm_command_stream(cmd1_bytes).unwrap();
        assert!(!stats1.incremental);
        assert!(stats1.text_runs >= 10);

        let mut edit_payload = Vec::new();
        edit_payload.extend_from_slice(&0u32.to_le_bytes());
        edit_payload.extend_from_slice(&0u32.to_le_bytes());
        edit_payload.extend_from_slice("[Δ]".as_bytes());
        let edit_req = WasmRpcSession::build_request_packet(0x02, 103, &edit_payload);
        let edit_rep = rpc.dispatch_packet(&edit_req);
        assert_eq!(WasmRpcSession::unpack_reply_packet(&edit_rep).unwrap().0, 0);

        let f2_req = WasmRpcSession::build_request_packet(0x06, 104, &0u32.to_le_bytes());
        let f2_rep = rpc.dispatch_packet(&f2_req);
        let (_, _, cmd2_bytes) = WasmRpcSession::unpack_reply_packet(&f2_rep).unwrap();
        let stats2 = replay_wasm_command_stream(cmd2_bytes).unwrap();
        assert!(stats2.incremental);
        assert!(cmd2_bytes.len() < cmd1_bytes.len() / 2);

        let mut tampered = cmd2_bytes.to_vec();
        let mid = tampered.len() / 2;
        tampered[mid] ^= 0xFF;
        assert!(decode_wasm_command_stream(&tampered).is_err());
    }
}
