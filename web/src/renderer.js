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

/**
 * Canonical rendering mode contracts for `pgx2-wasm` web hosts:
 * - `"rgba8"` and `"webgpu"` route through exact-DPI `pgx2-raster` straight sRGB RGBA8 pixel buffers
 *   (0-LSB parity with native CLI PNG rendering).
 * - `"pgxw"` is a fast-preview incremental Canvas2D vector/text replay mode that uses browser font
 *   rasterization and is intentionally non-pixel-accurate.
 */
export const PGX2_RENDER_MODE = Object.freeze({
  RGBA8: "rgba8",
  WEBGPU: "webgpu",
  PGXW_PREVIEW: "pgxw",
});

/**
 * Returns `true` when `mode` routes through pixel-accurate `pgx2-raster` RGBA8 rendering
 * (`"rgba8"` Canvas2D sRGB or `"webgpu"` sRGB textured quad), and `false` for fast-preview `"pgxw"`.
 * @param {string} mode
 */
export function isPixelAccurateRenderMode(mode) {
  return mode === PGX2_RENDER_MODE.RGBA8 || mode === PGX2_RENDER_MODE.WEBGPU;
}

/**
 * Compute an exact floating-point render DPI (`baseDpi * devicePixelRatio`) for 1:1 physical Retina
 * pixels, bounded to `36..=600` DPI and the `64 MiB` (`16,777,216` px) WASM framebuffer cap.
 * @param {number} baseDpi
 * @param {number} [devicePixelRatio]
 * @param {{ widthPt?: number, heightPt?: number }} [pageMetrics]
 */
export function computeExactRenderDpi(baseDpi, devicePixelRatio = 1, pageMetrics) {
  const safeBase = Number.isFinite(baseDpi) && baseDpi > 0 ? baseDpi : 96;
  const dpr = Number.isFinite(devicePixelRatio) ? Math.max(1, Math.min(3, devicePixelRatio)) : 1;
  let maxDpi = 600;
  if (
    pageMetrics &&
    Number.isFinite(pageMetrics.widthPt) &&
    Number.isFinite(pageMetrics.heightPt) &&
    pageMetrics.widthPt > 0 &&
    pageMetrics.heightPt > 0
  ) {
    const sqInches = (pageMetrics.widthPt / 72) * (pageMetrics.heightPt / 72);
    if (sqInches > 0) {
      const maxFramebufferPixels = 16_777_216;
      maxDpi = Math.min(600, Math.floor(Math.sqrt(maxFramebufferPixels / sqInches) * 100) / 100);
    }
  }
  return Math.max(36, Math.min(maxDpi, safeBase * dpr));
}

/**
 * Acquire a CanvasRenderingContext2D explicitly pinned to `"srgb"` so wide-gamut displays
 * (e.g. Display P3) preserve exact sRGB pixel values, falling back cleanly if a minimal mock
 * omits or rejects context attribute options.
 * @param {HTMLCanvasElement} canvas
 * @returns {CanvasRenderingContext2D | null}
 */
export function getSrgbCanvas2DContext(canvas) {
  let ctx = null;
  try {
    ctx = canvas.getContext("2d", { colorSpace: "srgb" });
  } catch {
    ctx = null;
  }
  if (!ctx) {
    ctx = canvas.getContext("2d");
  }
  return ctx;
}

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
 * Fullscreen textured quad WGSL shader for WebGPU RGBA8 page blitting with `alphaMode: "premultiplied"`.
 * `pgx2-raster` outputs straight (unpremultiplied) sRGB RGBA8, so the fragment shader premultiplies
 * `c.rgb * c.a` to match sRGB reference pixels accurately across opaque and translucent edges.
 */
export const PGX2_WEBGPU_WGSL = /* wgsl */ `
struct VsOut {
  @builtin(position) pos: vec4<f32>,
  @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
  var positions = array<vec2<f32>, 3>(
    vec2<f32>(-1.0, -3.0),
    vec2<f32>( 3.0,  1.0),
    vec2<f32>(-1.0,  1.0)
  );
  var uvs = array<vec2<f32>, 3>(
    vec2<f32>(0.0, 2.0),
    vec2<f32>(2.0, 0.0),
    vec2<f32>(0.0, 0.0)
  );
  var out: VsOut;
  out.pos = vec4<f32>(positions[idx], 0.0, 1.0);
  out.uv = uvs[idx];
  return out;
}

@group(0) @binding(0) var page_sampler: sampler;
@group(0) @binding(1) var page_tex: texture_2d<f32>;

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
  let c = textureSample(page_tex, page_sampler, in.uv);
  return vec4<f32>(c.rgb * c.a, c.a);
}
`;

/**
 * Fullscreen textured quad WGSL shader for WebGPU RGBA8 page blitting with `alphaMode: "opaque"`.
 * Composites straight sRGB RGBA8 over opaque white so pages always present with alpha = 1.0.
 */
export const PGX2_WEBGPU_OPAQUE_WGSL = /* wgsl */ `
struct VsOut {
  @builtin(position) pos: vec4<f32>,
  @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
  var positions = array<vec2<f32>, 3>(
    vec2<f32>(-1.0, -3.0),
    vec2<f32>( 3.0,  1.0),
    vec2<f32>(-1.0,  1.0)
  );
  var uvs = array<vec2<f32>, 3>(
    vec2<f32>(0.0, 2.0),
    vec2<f32>(2.0, 0.0),
    vec2<f32>(0.0, 0.0)
  );
  var out: VsOut;
  out.pos = vec4<f32>(positions[idx], 0.0, 1.0);
  out.uv = uvs[idx];
  return out;
}

@group(0) @binding(0) var page_sampler: sampler;
@group(0) @binding(1) var page_tex: texture_2d<f32>;

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
  let c = textureSample(page_tex, page_sampler, in.uv);
  return vec4<f32>(mix(vec3<f32>(1.0, 1.0, 1.0), c.rgb, c.a), 1.0);
}
`;

/** Returns true when WebGPU (`navigator.gpu`) is available in the current environment. */
export function isWebGpuSupported() {
  return typeof globalThis.navigator !== "undefined" && Boolean(globalThis.navigator.gpu);
}

/**
 * Render a Zero-Copy WASM RGBA8 pixel frame directly onto an HTMLCanvasElement.
 * Constructs a zero-copy `Uint8ClampedArray` view over `WebAssembly.Memory` (copying only
 * when backed by a `SharedArrayBuffer`, which `ImageData` rejects by specification).
 * @param {HTMLCanvasElement} canvas
 * @param {{ width: number, height: number, rgba: Uint8ClampedArray | Uint8Array }} frame
 */
export function blitRgbaToCanvas2D(canvas, frame) {
  if (canvas.width !== frame.width) canvas.width = frame.width;
  if (canvas.height !== frame.height) canvas.height = frame.height;
  const ctx = getSrgbCanvas2DContext(canvas);
  if (!ctx) throw new Error("CanvasRenderingContext2D unavailable");
  const isShared =
    typeof SharedArrayBuffer !== "undefined" && frame.rgba.buffer instanceof SharedArrayBuffer;
  const clamped = isShared
    ? new Uint8ClampedArray(frame.rgba)
    : frame.rgba instanceof Uint8ClampedArray
      ? frame.rgba
      : new Uint8ClampedArray(frame.rgba.buffer, frame.rgba.byteOffset, frame.rgba.byteLength);
  let imgData;
  try {
    imgData = new ImageData(clamped, frame.width, frame.height, { colorSpace: "srgb" });
  } catch {
    imgData = new ImageData(clamped, frame.width, frame.height);
  }
  ctx.putImageData(imgData, 0, 0);
}

/**
 * WebGPU RGBA8 textured-quad page renderer with sRGB color space, straight-to-premultiplied
 * (or opaque-white) alpha conversion, and automatic Canvas2D fallback.
 */
export class WebGpuPageRenderer {
  /**
   * @param {HTMLCanvasElement} canvas
   * @param {{ alphaMode?: "premultiplied" | "opaque" }} [options]
   */
  constructor(canvas, options) {
    this.canvas = canvas;
    this.alphaMode = options?.alphaMode === "opaque" ? "opaque" : "premultiplied";
    this.colorSpace = "srgb";
    this.backend = "uninitialized";
    this.device = null;
    this.context = null;
    this.format = "bgra8unorm";
    this.pipeline = null;
    this.sampler = null;
    this.texture = null;
    this.texWidth = 0;
    this.texHeight = 0;
  }

  /** Initialize WebGPU pipeline if available, otherwise fall back cleanly to Canvas2D. */
  async init() {
    if (!isWebGpuSupported()) {
      this.backend = "canvas2d";
      return this.backend;
    }
    try {
      const gpu = globalThis.navigator.gpu;
      const adapter = await gpu.requestAdapter();
      if (!adapter) {
        this.backend = "canvas2d";
        return this.backend;
      }
      const device = await adapter.requestDevice();
      const ctx = this.canvas.getContext("webgpu");
      if (!ctx) {
        this.backend = "canvas2d";
        return this.backend;
      }
      const format =
        typeof gpu.getPreferredCanvasFormat === "function"
          ? gpu.getPreferredCanvasFormat()
          : "bgra8unorm";
      ctx.configure({
        device,
        format,
        colorSpace: this.colorSpace,
        alphaMode: this.alphaMode,
      });
      const shaderCode =
        this.alphaMode === "opaque" ? PGX2_WEBGPU_OPAQUE_WGSL : PGX2_WEBGPU_WGSL;
      const module = device.createShaderModule({ code: shaderCode });
      const pipeline = device.createRenderPipeline({
        layout: "auto",
        vertex: { module, entryPoint: "vs_main" },
        fragment: { module, entryPoint: "fs_main", targets: [{ format }] },
        primitive: { topology: "triangle-list" },
      });
      const sampler = device.createSampler({ magFilter: "linear", minFilter: "linear" });
      this.device = device;
      this.context = ctx;
      this.format = format;
      this.pipeline = pipeline;
      this.sampler = sampler;
      this.backend = "webgpu";
      return this.backend;
    } catch {
      this.backend = "canvas2d";
      return this.backend;
    }
  }

  /**
   * Present an RGBA8 page frame via WebGPU (with 256-byte row alignment) or Canvas2D fallback.
   * @param {{ width: number, height: number, rgba: Uint8ClampedArray | Uint8Array }} frame
   */
  present(frame) {
    if (this.backend !== "webgpu" || !this.device || !this.context || !this.pipeline) {
      blitRgbaToCanvas2D(this.canvas, frame);
      return "canvas2d";
    }
    if (this.canvas.width !== frame.width) this.canvas.width = frame.width;
    if (this.canvas.height !== frame.height) this.canvas.height = frame.height;
    if (!this.texture || this.texWidth !== frame.width || this.texHeight !== frame.height) {
      if (this.texture && typeof this.texture.destroy === "function") {
        this.texture.destroy();
      }
      const usage =
        (typeof GPUTextureUsage !== "undefined"
          ? GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST
          : 0x06);
      this.texture = this.device.createTexture({
        size: [frame.width, frame.height, 1],
        format: "rgba8unorm",
        usage,
      });
      this.texWidth = frame.width;
      this.texHeight = frame.height;
    }
    const unpaddedRow = frame.width * 4;
    const alignedRow = Math.ceil(unpaddedRow / 256) * 256;
    let uploadData;
    if (alignedRow === unpaddedRow) {
      uploadData = new Uint8Array(frame.rgba.buffer, frame.rgba.byteOffset, frame.rgba.byteLength);
    } else {
      uploadData = new Uint8Array(alignedRow * frame.height);
      const src = new Uint8Array(frame.rgba.buffer, frame.rgba.byteOffset, frame.rgba.byteLength);
      for (let y = 0; y < frame.height; y += 1) {
        uploadData.set(
          src.subarray(y * unpaddedRow, (y + 1) * unpaddedRow),
          y * alignedRow
        );
      }
    }
    this.device.queue.writeTexture(
      { texture: this.texture },
      uploadData,
      { bytesPerRow: alignedRow, rowsPerImage: frame.height },
      [frame.width, frame.height, 1]
    );
    const bindGroup = this.device.createBindGroup({
      layout: this.pipeline.getBindGroupLayout(0),
      entries: [
        { binding: 0, resource: this.sampler },
        { binding: 1, resource: this.texture.createView() },
      ],
    });
    const encoder = this.device.createCommandEncoder();
    const pass = encoder.beginRenderPass({
      colorAttachments: [
        {
          view: this.context.getCurrentTexture().createView(),
          clearValue: { r: 1, g: 1, b: 1, a: 1 },
          loadOp: "clear",
          storeOp: "store",
        },
      ],
    });
    pass.setPipeline(this.pipeline);
    pass.setBindGroup(0, bindGroup);
    pass.draw(3, 1, 0, 0);
    pass.end();
    this.device.queue.submit([encoder.finish()]);
    return "webgpu";
  }

  dispose() {
    if (this.texture && typeof this.texture.destroy === "function") {
      this.texture.destroy();
    }
    this.texture = null;
    this.pipeline = null;
    this.context = null;
    this.device = null;
  }
}

/**
 * Safely replace a `<canvas>` node with a fresh unbound clone when switching
 * between mutually exclusive rendering contexts (`webgpu` <-> `2d`).
 * @param {HTMLCanvasElement} canvas
 * @returns {HTMLCanvasElement}
 */
export function swapCanvasElement(canvas) {
  if (!canvas || typeof canvas.cloneNode !== "function" || !canvas.parentNode) {
    return canvas;
  }
  const fresh = /** @type {HTMLCanvasElement} */ (canvas.cloneNode(false));
  fresh.width = canvas.width;
  fresh.height = canvas.height;
  canvas.parentNode.replaceChild(fresh, canvas);
  return fresh;
}

/**
 * Draw a rounded rectangle path onto a CanvasRenderingContext2D (using native `roundRect`
 * when available or an explicit arc path fallback).
 * @param {CanvasRenderingContext2D} ctx
 * @param {number} x
 * @param {number} y
 * @param {number} w
 * @param {number} h
 * @param {number} radius
 */
function fillRoundedRect(ctx, x, y, w, h, radius) {
  const r = Math.max(0, Math.min(radius, Math.abs(w) / 2, Math.abs(h) / 2));
  if (r <= 0.01) {
    ctx.fillRect(x, y, w, h);
    return;
  }
  ctx.beginPath();
  if (typeof ctx.roundRect === "function") {
    ctx.roundRect(x, y, w, h, r);
  } else {
    ctx.moveTo(x + r, y);
    ctx.lineTo(x + w - r, y);
    ctx.quadraticCurveTo(x + w, y, x + w, y + r);
    ctx.lineTo(x + w, y + h - r);
    ctx.quadraticCurveTo(x + w, y + h, x + w - r, y + h);
    ctx.lineTo(x + r, y + h);
    ctx.quadraticCurveTo(x, y + h, x, y + h - r);
    ctx.lineTo(x, y + r);
    ctx.quadraticCurveTo(x, y, x + r, y);
    ctx.closePath();
  }
  ctx.fill();
}

/**
 * Draw a sanitized inline SVG fragment onto Canvas2D without external fetches or scripts.
 * Parses basic vector primitives synchronously and also upgrades via `Image` data URI in browsers.
 * @param {CanvasRenderingContext2D} ctx
 * @param {number} x
 * @param {number} y
 * @param {string} svg
 */
function drawSvgFragment(ctx, x, y, svg) {
  if (!svg) return;
  ctx.save();
  ctx.translate(x, y);
  const rectRe = /<rect\b([^>]*)\/?>/gi;
  let m;
  while ((m = rectRe.exec(svg)) !== null) {
    const attrs = m[1];
    const rx = Number(/x="([^"]+)"/.exec(attrs)?.[1] || 0);
    const ry = Number(/y="([^"]+)"/.exec(attrs)?.[1] || 0);
    const rw = Number(/width="([^"]+)"/.exec(attrs)?.[1] || 0);
    const rh = Number(/height="([^"]+)"/.exec(attrs)?.[1] || 0);
    const fill = /fill="([^"]+)"/.exec(attrs)?.[1];
    const stroke = /stroke="([^"]+)"/.exec(attrs)?.[1];
    if (rw > 0 && rh > 0) {
      if (fill && fill !== "none") {
        ctx.fillStyle = fill;
        ctx.fillRect(rx, ry, rw, rh);
      }
      if (stroke && stroke !== "none") {
        ctx.strokeStyle = stroke;
        ctx.lineWidth = Number(/stroke-width="([^"]+)"/.exec(attrs)?.[1] || 1);
        ctx.strokeRect(rx, ry, rw, rh);
      }
    }
  }
  const lineRe = /<line\b([^>]*)\/?>/gi;
  while ((m = lineRe.exec(svg)) !== null) {
    const attrs = m[1];
    const x1 = Number(/x1="([^"]+)"/.exec(attrs)?.[1] || 0);
    const y1 = Number(/y1="([^"]+)"/.exec(attrs)?.[1] || 0);
    const x2 = Number(/x2="([^"]+)"/.exec(attrs)?.[1] || 0);
    const y2 = Number(/y2="([^"]+)"/.exec(attrs)?.[1] || 0);
    const stroke = /stroke="([^"]+)"/.exec(attrs)?.[1] || "#334155";
    ctx.strokeStyle = stroke;
    ctx.lineWidth = Number(/stroke-width="([^"]+)"/.exec(attrs)?.[1] || 1);
    ctx.beginPath();
    ctx.moveTo(x1, y1);
    ctx.lineTo(x2, y2);
    ctx.stroke();
  }
  if (typeof Path2D === "function") {
    const pathRe = /<path\b([^>]*)\/?>/gi;
    while ((m = pathRe.exec(svg)) !== null) {
      const attrs = m[1];
      const d = /\bd="([^"]+)"/.exec(attrs)?.[1];
      if (!d) continue;
      const p = new Path2D(d);
      const fill = /fill="([^"]+)"/.exec(attrs)?.[1];
      const stroke = /stroke="([^"]+)"/.exec(attrs)?.[1];
      if (fill && fill !== "none") {
        ctx.fillStyle = fill;
        ctx.fill(p);
      }
      if (stroke && stroke !== "none") {
        ctx.strokeStyle = stroke;
        ctx.lineWidth = Number(/stroke-width="([^"]+)"/.exec(attrs)?.[1] || 1);
        ctx.stroke(p);
      }
    }
  }
  ctx.restore();

  if (typeof globalThis.Image === "function") {
    const wrapped = svg.trim().startsWith("<svg")
      ? svg
      : `<svg xmlns="http://www.w3.org/2000/svg">${svg}</svg>`;
    const img = new globalThis.Image();
    img.onload = () => {
      try {
        ctx.drawImage(img, x, y);
      } catch {
        // Ignore stale canvas draws after frame swap.
      }
    };
    img.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(wrapped)}`;
  }
}

/**
 * Fast-preview replay of a decoded `PGXW` binary command stream directly onto a CanvasRenderingContext2D.
 * Uses browser Canvas2D font rasterization and vector primitives for low-latency preview;
 * for 0-LSB pixel-accurate parity with native rendering, route through `blitRgbaToCanvas2D`
 * or `WebGpuPageRenderer` using `renderPageRgbaExactDpiZeroCopy`.
 * @param {HTMLCanvasElement} canvas
 * @param {Uint8Array} pgxwBytes
 */
export function renderPgxwToCanvas2D(canvas, pgxwBytes) {
  const { commands } = decodePgxwStream(pgxwBytes);
  const ctx = getSrgbCanvas2DContext(canvas);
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
        fillRoundedRect(ctx, cmd.x, cmd.y, cmd.w, cmd.h, cmd.radius || 0);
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
        const style = `${cmd.italic ? "italic " : ""}${cmd.bold ? "700 " : "400 "}${cmd.fontPx.toFixed(1)}px "Carlito", "Helvetica Neue", Helvetica, Arial, sans-serif`;
        ctx.font = style;
        ctx.fillStyle = rgbaToCss(cmd.rgba);
        ctx.fillText(cmd.text, cmd.x, cmd.baselineY);
        break;
      }
      case "DrawSvgFragmentUtf8":
        drawSvgFragment(ctx, cmd.x, cmd.y, cmd.svg);
        break;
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
