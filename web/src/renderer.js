/**
 * PGXW binary command stream decoder + Canvas2D executor + Zero-Copy RGBA8 blitter.
 */

const textDecoder = new TextDecoder("utf-8");

export const PGXW_OP = Object.freeze({
  BEGIN_FRAME: 0x01,
  SET_SCISSOR_TILE: 0x02,
  CLEAR_RECT_RGBA: 0x03,
  FILL_RECT_RGBA: 0x04,
  STROKE_LINE_RGBA: 0x05,
  DRAW_TEXT_RUN_UTF8: 0x06,
  DRAW_SVG_FRAGMENT_UTF8: 0x07,
  END_FRAME_CHECKSUM64: 0x7f,
});

function fnv1a64(bytes) {
  let h = 0xcbf29ce484222325n;
  const prime = 0x00000100000001b3n;
  const mask = 0xffffffffffffffffn;
  for (let i = 0; i < bytes.length; i += 1) {
    h ^= BigInt(bytes[i]);
    h = (h * prime) & mask;
  }
  return h;
}

/** @param {number} rgba */
function rgbaToCss(rgba) {
  const r = (rgba >>> 24) & 0xff;
  const g = (rgba >>> 16) & 0xff;
  const b = (rgba >>> 8) & 0xff;
  const a = (rgba & 0xff) / 255;
  return `rgba(${r},${g},${b},${a.toFixed(4)})`;
}

/**
 * Decode a binary `PGXW` command stream with strict FNV-1a 64-bit checksum validation.
 * @param {Uint8Array} bytes
 */
export function decodePgxwStream(bytes) {
  if (!(bytes instanceof Uint8Array) || bytes.byteLength < 33) {
    throw new Error("PGXW stream too short");
  }
  if (bytes[0] !== 0x50 || bytes[1] !== 0x47 || bytes[2] !== 0x58 || bytes[3] !== 0x57) {
    throw new Error("Invalid PGXW magic header");
  }
  const dv = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const version = dv.getUint16(4, true);
  if (version !== 1) {
    throw new Error(`Unsupported PGXW version ${version}`);
  }
  const cmdCount = dv.getUint32(20, true);
  let pos = 24;
  const commands = [];

  for (let i = 0; i < cmdCount; i += 1) {
    if (pos >= bytes.byteLength) throw new Error("Truncated PGXW command stream");
    const op = bytes[pos++];
    switch (op) {
      case PGXW_OP.BEGIN_FRAME: {
        const pageIndex = dv.getUint32(pos, true);
        const widthPx = dv.getUint32(pos + 4, true);
        const heightPx = dv.getUint32(pos + 8, true);
        const incremental = bytes[pos + 12] !== 0;
        pos += 13;
        commands.push({ op, kind: "BeginFrame", pageIndex, widthPx, heightPx, incremental });
        break;
      }
      case PGXW_OP.SET_SCISSOR_TILE: {
        const tileIndex = dv.getUint32(pos, true);
        const x0 = dv.getInt32(pos + 4, true);
        const y0 = dv.getInt32(pos + 8, true);
        const x1 = dv.getInt32(pos + 12, true);
        const y1 = dv.getInt32(pos + 16, true);
        pos += 20;
        commands.push({ op, kind: "SetScissorTile", tileIndex, x0, y0, x1, y1 });
        break;
      }
      case PGXW_OP.CLEAR_RECT_RGBA: {
        const x = dv.getFloat32(pos, true);
        const y = dv.getFloat32(pos + 4, true);
        const w = dv.getFloat32(pos + 8, true);
        const h = dv.getFloat32(pos + 12, true);
        const rgba = dv.getUint32(pos + 16, true);
        pos += 20;
        commands.push({ op, kind: "ClearRectRgba", x, y, w, h, rgba });
        break;
      }
      case PGXW_OP.FILL_RECT_RGBA: {
        const x = dv.getFloat32(pos, true);
        const y = dv.getFloat32(pos + 4, true);
        const w = dv.getFloat32(pos + 8, true);
        const h = dv.getFloat32(pos + 12, true);
        const radius = dv.getFloat32(pos + 16, true);
        const rgba = dv.getUint32(pos + 20, true);
        pos += 24;
        commands.push({ op, kind: "FillRectRgba", x, y, w, h, radius, rgba });
        break;
      }
      case PGXW_OP.STROKE_LINE_RGBA: {
        const x0 = dv.getFloat32(pos, true);
        const y0 = dv.getFloat32(pos + 4, true);
        const x1 = dv.getFloat32(pos + 8, true);
        const y1 = dv.getFloat32(pos + 12, true);
        const width = dv.getFloat32(pos + 16, true);
        const rgba = dv.getUint32(pos + 20, true);
        pos += 24;
        commands.push({ op, kind: "StrokeLineRgba", x0, y0, x1, y1, width, rgba });
        break;
      }
      case PGXW_OP.DRAW_TEXT_RUN_UTF8: {
        const x = dv.getFloat32(pos, true);
        const baselineY = dv.getFloat32(pos + 4, true);
        const fontPx = dv.getFloat32(pos + 8, true);
        const flags = bytes[pos + 12];
        const rgba = dv.getUint32(pos + 13, true);
        const tlen = dv.getUint32(pos + 17, true);
        pos += 21;
        const text = textDecoder.decode(bytes.subarray(pos, pos + tlen));
        pos += tlen;
        commands.push({
          op,
          kind: "DrawTextRunUtf8",
          x,
          baselineY,
          fontPx,
          bold: (flags & 1) !== 0,
          italic: (flags & 2) !== 0,
          rgba,
          text,
        });
        break;
      }
      case PGXW_OP.DRAW_SVG_FRAGMENT_UTF8: {
        const x = dv.getFloat32(pos, true);
        const y = dv.getFloat32(pos + 4, true);
        const slen = dv.getUint32(pos + 8, true);
        pos += 12;
        const svg = textDecoder.decode(bytes.subarray(pos, pos + slen));
        pos += slen;
        commands.push({ op, kind: "DrawSvgFragmentUtf8", x, y, svg });
        break;
      }
      case PGXW_OP.END_FRAME_CHECKSUM64: {
        const expected = dv.getBigUint64(pos, true);
        const actual = fnv1a64(bytes.subarray(0, pos - 1));
        if (actual !== expected) {
          throw new Error(`PGXW checksum mismatch: expected=${expected} actual=${actual}`);
        }
        pos += 8;
        commands.push({ op, kind: "EndFrameChecksum64", checksum: expected });
        break;
      }
      default:
        throw new Error(`Unknown PGXW opcode 0x${op.toString(16)}`);
    }
  }
  return { version, commands };
}

/**
 * Render a Zero-Copy WASM RGBA8 pixel frame directly onto an HTMLCanvasElement.
 * Uses `ImageData` backed by a `Uint8ClampedArray` copy/view.
 * @param {HTMLCanvasElement} canvas
 * @param {{ width: number, height: number, rgba: Uint8ClampedArray | Uint8Array }} frame
 */
export function blitRgbaToCanvas2D(canvas, frame) {
  if (canvas.width !== frame.width) canvas.width = frame.width;
  if (canvas.height !== frame.height) canvas.height = frame.height;
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Error("CanvasRenderingContext2D unavailable");
  const clamped =
    frame.rgba instanceof Uint8ClampedArray
      ? new Uint8ClampedArray(frame.rgba)
      : new Uint8ClampedArray(frame.rgba.buffer, frame.rgba.byteOffset, frame.rgba.byteLength).slice();
  const imgData = new ImageData(clamped, frame.width, frame.height);
  ctx.putImageData(imgData, 0, 0);
}

/**
 * Replay a decoded `PGXW` binary command stream directly onto a CanvasRenderingContext2D.
 * @param {HTMLCanvasElement} canvas
 * @param {Uint8Array} pgxwBytes
 */
export function renderPgxwToCanvas2D(canvas, pgxwBytes) {
  const { commands } = decodePgxwStream(pgxwBytes);
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Error("CanvasRenderingContext2D unavailable");
  let clipped = false;
  for (const cmd of commands) {
    switch (cmd.kind) {
      case "BeginFrame":
        if (canvas.width !== cmd.widthPx) canvas.width = cmd.widthPx;
        if (canvas.height !== cmd.heightPx) canvas.height = cmd.heightPx;
        break;
      case "SetScissorTile":
        if (clipped) ctx.restore();
        ctx.save();
        ctx.beginPath();
        ctx.rect(cmd.x0, cmd.y0, cmd.x1 - cmd.x0, cmd.y1 - cmd.y0);
        ctx.clip();
        clipped = true;
        break;
      case "ClearRectRgba":
        ctx.fillStyle = rgbaToCss(cmd.rgba);
        ctx.fillRect(cmd.x, cmd.y, cmd.w, cmd.h);
        break;
      case "FillRectRgba":
        ctx.fillStyle = rgbaToCss(cmd.rgba);
        ctx.fillRect(cmd.x, cmd.y, cmd.w, cmd.h);
        break;
      case "StrokeLineRgba":
        ctx.strokeStyle = rgbaToCss(cmd.rgba);
        ctx.lineWidth = Math.max(0.5, cmd.width);
        ctx.beginPath();
        ctx.moveTo(cmd.x0, cmd.y0);
        ctx.lineTo(cmd.x1, cmd.y1);
        ctx.stroke();
        break;
      case "DrawTextRunUtf8": {
        const style = `${cmd.italic ? "italic " : ""}${cmd.bold ? "700 " : "400 "}${cmd.fontPx.toFixed(1)}px "Helvetica Neue", Helvetica, Arial, sans-serif`;
        ctx.font = style;
        ctx.fillStyle = rgbaToCss(cmd.rgba);
        ctx.fillText(cmd.text, cmd.x, cmd.baselineY);
        break;
      }
      case "EndFrameChecksum64":
        if (clipped) {
          ctx.restore();
          clipped = false;
        }
        break;
      default:
        break;
    }
  }
  return commands.length;
}
