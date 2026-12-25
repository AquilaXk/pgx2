/**
 * pgx2-wasm — Real WebAssembly C-ABI Loader & Multi-Session Runtime.
 * Supports Node.js ESM and Browser (including opaque-origin sandboxed iframes).
 */

export const PGX2_MAX_DOCUMENT_BYTES = 64 * 1024 * 1024; // 64 MiB

const textEncoder = new TextEncoder();
const textDecoder = new TextDecoder("utf-8");

/**
 * Load and instantiate `pgx2_wasm.wasm` from bytes, URL, or default sibling `../dist/pgx2_wasm.wasm`.
 * @param {Uint8Array | ArrayBuffer | URL | string} [source]
 */
export async function loadPgx2Wasm(source) {
  let bytes;
  if (source instanceof Uint8Array) {
    bytes = source;
  } else if (source instanceof ArrayBuffer) {
    bytes = new Uint8Array(source);
  } else {
    const targetUrl =
      source instanceof URL
        ? source
        : typeof source === "string"
          ? new URL(source, import.meta.url)
          : new URL("../dist/pgx2_wasm.wasm", import.meta.url);
    if (targetUrl.protocol === "file:") {
      const fs = await import("node:fs");
      bytes = new Uint8Array(fs.readFileSync(targetUrl));
    } else {
      const resp = await fetch(targetUrl);
      if (!resp.ok) {
        throw new Error(`Failed to fetch pgx2_wasm.wasm (${resp.status} ${resp.statusText})`);
      }
      bytes = new Uint8Array(await resp.arrayBuffer());
    }
  }

  const { instance } = await WebAssembly.instantiate(bytes, {});
  const exports = /** @type {Record<string, any>} */ (instance.exports);
  const wasm = new Pgx2WasmModule(exports);
  wasm.seedHostEntropy();
  return wasm;
}

export class Pgx2WasmModule {
  /** @param {Record<string, any>} exports */
  constructor(exports) {
    this.exports = exports;
    /** @type {WebAssembly.Memory} */
    this.memory = exports.memory;
  }

  /** Supply 32 bytes of host CSPRNG entropy into wasm32 pgx2-crypto. */
  seedHostEntropy(seedBytes) {
    const seed = seedBytes instanceof Uint8Array && seedBytes.length === 32 ? seedBytes : new Uint8Array(32);
    if (!seedBytes && globalThis.crypto && typeof globalThis.crypto.getRandomValues === "function") {
      globalThis.crypto.getRandomValues(seed);
    } else if (!seedBytes) {
      for (let i = 0; i < 32; i += 1) seed[i] = (i * 37 + 17) & 0xff;
    }
    const ptr = this.allocAndCopy(seed);
    try {
      this.exports.pgx2_set_entropy_seed(ptr, seed.length);
    } finally {
      this.exports.pgx2_dealloc(ptr, seed.length);
    }
  }

  /** Sync monotonic clock nanoseconds into wasm32 pgx2-query. */
  syncHostClock() {
    if (typeof this.exports.pgx2_set_clock_ns === "function") {
      const ms = typeof performance !== "undefined" ? performance.now() : Date.now();
      this.exports.pgx2_set_clock_ns(BigInt(Math.floor(ms * 1_000_000)));
    }
  }

  /** @param {Uint8Array} bytes */
  allocAndCopy(bytes) {
    const len = bytes.byteLength;
    const ptr = this.exports.pgx2_alloc(len);
    if (!ptr && len > 0) {
      throw new Error(`pgx2_alloc(${len}) returned null`);
    }
    if (len > 0) {
      new Uint8Array(this.memory.buffer, ptr, len).set(bytes);
    }
    return ptr;
  }

  /**
   * Read an ephemeral zero-copy Uint8Array view directly over WASM linear memory.
   * Caller must copy if retaining across subsequent WASM calls.
   * @param {number} ptr
   * @param {number} len
   */
  viewBytes(ptr, len) {
    if (!ptr || len <= 0) return new Uint8Array(0);
    return new Uint8Array(this.memory.buffer, ptr, len);
  }

  /** Verify whether bytes represent a valid `.pages` (IWA or Pages '09) container. */
  verifyBytes(bytes) {
    if (!(bytes instanceof Uint8Array) || bytes.byteLength === 0 || bytes.byteLength > PGX2_MAX_DOCUMENT_BYTES) {
      return false;
    }
    const ptr = this.allocAndCopy(bytes);
    try {
      return this.exports.pgx2_verify_bytes(ptr, bytes.byteLength) === 1;
    } finally {
      this.exports.pgx2_dealloc(ptr, bytes.byteLength);
    }
  }

  /** Create a new independent document session handle. */
  createSession() {
    const handle = this.exports.pgx2_session_new();
    if (!handle) {
      throw new Error("pgx2_session_new failed");
    }
    return new Pgx2Session(this, handle);
  }

  /** Create a new session pre-populated with the built-in rich synthetic sample document. */
  createSample() {
    const session = this.createSession();
    try {
      session.createSample();
      return session;
    } catch (err) {
      session.free();
      throw err;
    }
  }
}

export class Pgx2Session {
  /**
   * @param {Pgx2WasmModule} mod
   * @param {number} handle
   */
  constructor(mod, handle) {
    this.mod = mod;
    this.handle = handle;
    this.closed = false;
  }

  assertOpen() {
    if (this.closed) {
      throw new Error("Pgx2Session has already been freed");
    }
  }

  lastError() {
    const ex = this.mod.exports;
    const len = ex.pgx2_last_error(this.handle);
    if (len <= 0) return "";
    const ptr = ex.pgx2_last_error_ptr(this.handle);
    return textDecoder.decode(this.mod.viewBytes(ptr, len));
  }

  /** @param {number} rc @param {string} op */
  checkRc(rc, op) {
    if (rc < 0) {
      const detail = this.lastError();
      throw new Error(`${op} failed (rc=${rc}): ${detail || "unknown error"}`);
    }
    return rc;
  }

  /** Register TTF/OTF/TTC font bytes into this session's font registry (host-fonts-v1). */
  registerFontBytes(family, bytes, faceIndex = 0) {
    this.assertOpen();
    const nameBytes = textEncoder.encode(family);
    const namePtr = this.mod.allocAndCopy(nameBytes);
    const dataPtr = this.mod.allocAndCopy(bytes);
    try {
      const rc = this.mod.exports.pgx2_register_font_bytes(
        this.handle,
        namePtr,
        nameBytes.byteLength,
        dataPtr,
        bytes.byteLength,
        faceIndex >>> 0
      );
      this.checkRc(rc, "pgx2_register_font_bytes");
    } finally {
      this.mod.exports.pgx2_dealloc(namePtr, nameBytes.byteLength);
      this.mod.exports.pgx2_dealloc(dataPtr, bytes.byteLength);
    }
  }

  /** Open a `.pages` archive (up to 64 MiB). */
  openBytes(bytes) {
    this.assertOpen();
    if (!(bytes instanceof Uint8Array) || bytes.byteLength === 0 || bytes.byteLength > PGX2_MAX_DOCUMENT_BYTES) {
      throw new Error(`pgx2_open_bytes rejected payload of ${bytes ? bytes.byteLength : 0} bytes (max 64 MiB)`);
    }
    this.mod.syncHostClock();
    const ptr = this.mod.allocAndCopy(bytes);
    try {
      const rc = this.mod.exports.pgx2_open_bytes(this.handle, ptr, bytes.byteLength);
      this.checkRc(rc, "pgx2_open_bytes");
      return { pageCount: this.pageCount() };
    } finally {
      this.mod.exports.pgx2_dealloc(ptr, bytes.byteLength);
    }
  }

  /** Initialize a blank A4 document in this session. */
  createBlank() {
    this.assertOpen();
    this.mod.syncHostClock();
    this.checkRc(this.mod.exports.pgx2_create_blank(this.handle), "pgx2_create_blank");
  }

  /** Initialize a rich multi-feature synthetic sample `.pages` document in this session. */
  createSample() {
    this.assertOpen();
    this.mod.syncHostClock();
    const pageCount = this.checkRc(
      this.mod.exports.pgx2_create_sample(this.handle),
      "pgx2_create_sample"
    );
    return { pageCount };
  }

  /** Number of paginated pages in the currently open document. */
  pageCount() {
    this.assertOpen();
    return this.checkRc(this.mod.exports.pgx2_page_count(this.handle), "pgx2_page_count");
  }

  /**
   * Render a page to Zero-Copy RGBA8 pixels directly inside WebAssembly.Memory.
   * Returns `{ width, height, ptr, byteLength, rgba }` where `rgba` is a zero-copy
   * `Uint8ClampedArray` view backed by `WebAssembly.Memory`.
   */
  renderPageRgbaZeroCopy(pageIndex = 0, dpi = 96) {
    this.assertOpen();
    this.mod.syncHostClock();
    const ex = this.mod.exports;
    this.checkRc(ex.pgx2_render_page_rgba(this.handle, pageIndex >>> 0, dpi >>> 0), "pgx2_render_page_rgba");
    const ptr = ex.pgx2_last_rgba_ptr(this.handle);
    const byteLength = ex.pgx2_last_rgba_len(this.handle);
    const width = ex.pgx2_last_rgba_width(this.handle);
    const height = ex.pgx2_last_rgba_height(this.handle);
    const rgba = new Uint8ClampedArray(this.mod.memory.buffer, ptr, byteLength);
    return { width, height, ptr, byteLength, rgba };
  }

  /** Render a page and return an owned copy of its RGBA8 pixel buffer. */
  renderPageRgba(pageIndex = 0, dpi = 96) {
    const view = this.renderPageRgbaZeroCopy(pageIndex, dpi);
    return {
      width: view.width,
      height: view.height,
      rgba: new Uint8Array(view.rgba),
    };
  }

  /** Render a page to a compiled binary `PGXW` Canvas2D command stream. */
  renderPgxw(pageIndex = 0, dpi = 96) {
    this.assertOpen();
    this.mod.syncHostClock();
    const ex = this.mod.exports;
    const len = this.checkRc(ex.pgx2_render_pgxw(this.handle, pageIndex >>> 0, dpi >>> 0), "pgx2_render_pgxw");
    const ptr = ex.pgx2_last_out_ptr(this.handle);
    return new Uint8Array(this.mod.viewBytes(ptr, len));
  }

  /** Replace a UTF-16 code-unit range `[start, end)` with `text`. */
  replaceUtf16(start, end, text) {
    this.assertOpen();
    const utf8 = textEncoder.encode(text);
    const ptr = this.mod.allocAndCopy(utf8);
    try {
      const rc = this.mod.exports.pgx2_edit_replace_utf16(
        this.handle,
        start >>> 0,
        end >>> 0,
        ptr,
        utf8.byteLength
      );
      this.checkRc(rc, "pgx2_edit_replace_utf16");
    } finally {
      this.mod.exports.pgx2_dealloc(ptr, utf8.byteLength);
    }
  }

  undo() {
    this.assertOpen();
    this.checkRc(this.mod.exports.pgx2_undo(this.handle), "pgx2_undo");
  }

  redo() {
    this.assertOpen();
    this.checkRc(this.mod.exports.pgx2_redo(this.handle), "pgx2_redo");
  }

  exportPdf() {
    this.assertOpen();
    const ex = this.mod.exports;
    const len = this.checkRc(ex.pgx2_export_pdf(this.handle), "pgx2_export_pdf");
    const ptr = ex.pgx2_last_out_ptr(this.handle);
    return new Uint8Array(this.mod.viewBytes(ptr, len));
  }

  exportPages() {
    this.assertOpen();
    const ex = this.mod.exports;
    const len = this.checkRc(ex.pgx2_save_pages(this.handle), "pgx2_save_pages");
    const ptr = ex.pgx2_last_out_ptr(this.handle);
    return new Uint8Array(this.mod.viewBytes(ptr, len));
  }

  exportDocx() {
    this.assertOpen();
    const ex = this.mod.exports;
    const len = this.checkRc(ex.pgx2_export_docx(this.handle), "pgx2_export_docx");
    const ptr = ex.pgx2_last_out_ptr(this.handle);
    return new Uint8Array(this.mod.viewBytes(ptr, len));
  }

  exportHtml() {
    this.assertOpen();
    const ex = this.mod.exports;
    const len = this.checkRc(ex.pgx2_export_html(this.handle), "pgx2_export_html");
    const ptr = ex.pgx2_last_out_ptr(this.handle);
    return new Uint8Array(this.mod.viewBytes(ptr, len));
  }

  verifyBytes(bytes) {
    return this.mod.verifyBytes(bytes);
  }

  /** Update the session caret offset in UTF-16 code units. */
  setCaretUtf16(offset = 0) {
    this.assertOpen();
    this.checkRc(this.mod.exports.pgx2_set_caret_utf16(this.handle, offset >>> 0), "pgx2_set_caret_utf16");
  }

  /**
   * Compute real layout caret coordinates in pixels for `utf16Offset` (or the active caret when omitted).
   * @param {number} [utf16Offset]
   * @param {number} [dpi]
   */
  getCaretRect(utf16Offset = -1, dpi = 96) {
    this.assertOpen();
    this.mod.syncHostClock();
    const ex = this.mod.exports;
    const offArg = typeof utf16Offset === "number" && utf16Offset >= 0 ? utf16Offset | 0 : -1;
    const len = this.checkRc(
      ex.pgx2_get_caret_rect_json(this.handle, offArg, dpi >>> 0),
      "pgx2_get_caret_rect_json"
    );
    const ptr = ex.pgx2_last_out_ptr(this.handle);
    return JSON.parse(textDecoder.decode(this.mod.viewBytes(ptr, len)));
  }

  /**
   * Read a range of body paragraphs `[start, start + count)` for host office shell Copilot RPCs.
   * @param {number} [start]
   * @param {number} [count]
   */
  readParagraphRange(start = 0, count = 20) {
    this.assertOpen();
    const ex = this.mod.exports;
    const len = this.checkRc(
      ex.pgx2_read_paragraph_range_json(this.handle, start >>> 0, count >>> 0),
      "pgx2_read_paragraph_range_json"
    );
    const ptr = ex.pgx2_last_out_ptr(this.handle);
    return JSON.parse(textDecoder.decode(this.mod.viewBytes(ptr, len)));
  }

  /**
   * Apply structured Copilot edits (`{ edits: [{ paragraphIndex, text } | { startUtf16, endUtf16, text }] }`).
   * @param {unknown} payload
   */
  applyCopilotEdits(payload) {
    this.assertOpen();
    const jsonStr = typeof payload === "string" ? payload : JSON.stringify(payload);
    const utf8 = textEncoder.encode(jsonStr);
    const ptr = this.mod.allocAndCopy(utf8);
    try {
      const ex = this.mod.exports;
      const len = this.checkRc(
        ex.pgx2_apply_copilot_edits(this.handle, ptr, utf8.byteLength),
        "pgx2_apply_copilot_edits"
      );
      const outPtr = ex.pgx2_last_out_ptr(this.handle);
      return JSON.parse(textDecoder.decode(this.mod.viewBytes(outPtr, len)));
    } finally {
      this.mod.exports.pgx2_dealloc(ptr, utf8.byteLength);
    }
  }

  getState() {
    this.assertOpen();
    const ex = this.mod.exports;
    const len = this.checkRc(ex.pgx2_get_state_json(this.handle), "pgx2_get_state_json");
    const ptr = ex.pgx2_last_out_ptr(this.handle);
    const json = textDecoder.decode(this.mod.viewBytes(ptr, len));
    return JSON.parse(json);
  }

  free() {
    if (!this.closed) {
      this.closed = true;
      this.mod.exports.pgx2_session_free(this.handle);
    }
  }
}
