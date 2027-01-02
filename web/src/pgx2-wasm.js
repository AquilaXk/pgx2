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
  if (globalThis.crypto && typeof globalThis.crypto.getRandomValues === "function") {
    wasm.seedHostEntropy();
  }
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
    let seed;
    if (seedBytes !== undefined) {
      if (!(seedBytes instanceof Uint8Array) || seedBytes.length !== 32) {
        throw new Error("seedHostEntropy requires a 32-byte Uint8Array");
      }
      seed = seedBytes;
    } else if (globalThis.crypto && typeof globalThis.crypto.getRandomValues === "function") {
      seed = new Uint8Array(32);
      globalThis.crypto.getRandomValues(seed);
    } else {
      throw new Error("CSPRNG unavailable: crypto.getRandomValues is required for encryption");
    }
    const ptr = this.allocAndCopy(seed);
    try {
      this.exports.pgx2_set_entropy_seed(ptr, seed.length);
    } finally {
      if (ptr && seed.length > 0) {
        new Uint8Array(this.memory.buffer, ptr, seed.length).fill(0);
      }
      this.exports.pgx2_dealloc(ptr, seed.length);
      if (seedBytes === undefined) {
        seed.fill(0);
      }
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

  /** Inspect raw archive bytes to detect container format, `.iwpv2` encryption, and password hint. */
  inspectBytes(bytes) {
    if (!(bytes instanceof Uint8Array) || bytes.byteLength === 0 || bytes.byteLength > PGX2_MAX_DOCUMENT_BYTES) {
      return {
        valid: false,
        encrypted: false,
        formatKind: "invalid",
        passwordHint: null,
        iterations: 0,
        encryptedEntryCount: 0,
      };
    }
    const ptr = this.allocAndCopy(bytes);
    try {
      const len = this.exports.pgx2_inspect_bytes_json(ptr, bytes.byteLength);
      if (len <= 0) {
        return {
          valid: false,
          encrypted: false,
          formatKind: "unknown",
          passwordHint: null,
          iterations: 0,
          encryptedEntryCount: 0,
        };
      }
      const outPtr = this.exports.pgx2_global_out_ptr();
      return JSON.parse(textDecoder.decode(this.viewBytes(outPtr, len)));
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

  /** @param {number} len */
  readLastOutBytes(len) {
    const ptr = this.mod.exports.pgx2_last_out_ptr(this.handle);
    return new Uint8Array(this.mod.viewBytes(ptr, len));
  }

  /** @param {number} len */
  readLastOutJson(len) {
    const ptr = this.mod.exports.pgx2_last_out_ptr(this.handle);
    return JSON.parse(textDecoder.decode(this.mod.viewBytes(ptr, len)));
  }

  /** @param {string} str */
  withUtf8Arg(str, fn) {
    const utf8 = textEncoder.encode(str);
    const ptr = this.mod.allocAndCopy(utf8);
    try {
      return fn(ptr, utf8.byteLength);
    } finally {
      this.mod.exports.pgx2_dealloc(ptr, utf8.byteLength);
    }
  }

  /** @param {Uint8Array} bytes */
  assertDocumentBounds(bytes, op) {
    if (!(bytes instanceof Uint8Array) || bytes.byteLength === 0 || bytes.byteLength > PGX2_MAX_DOCUMENT_BYTES) {
      throw new Error(`${op} rejected payload of ${bytes ? bytes.byteLength : 0} bytes (max 64 MiB)`);
    }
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
    this.assertDocumentBounds(bytes, "pgx2_open_bytes");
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

  /** Decrypt and open a password-protected `.iwpv2` `.pages` archive. */
  openBytesWithPassword(bytes, password) {
    this.assertOpen();
    this.assertDocumentBounds(bytes, "pgx2_open_bytes_with_password");
    this.mod.syncHostClock();
    const ptr = this.mod.allocAndCopy(bytes);
    const pwBytes = textEncoder.encode(String(password ?? ""));
    const pwPtr = this.mod.allocAndCopy(pwBytes);
    try {
      const rc = this.mod.exports.pgx2_open_bytes_with_password(
        this.handle,
        ptr,
        bytes.byteLength,
        pwPtr,
        pwBytes.byteLength
      );
      this.checkRc(rc, "pgx2_open_bytes_with_password");
      return { pageCount: this.pageCount() };
    } finally {
      if (pwPtr && pwBytes.byteLength > 0) {
        new Uint8Array(this.mod.memory.buffer, pwPtr, pwBytes.byteLength).fill(0);
      }
      pwBytes.fill(0);
      this.mod.exports.pgx2_dealloc(pwPtr, pwBytes.byteLength);
      this.mod.exports.pgx2_dealloc(ptr, bytes.byteLength);
    }
  }

  /** Open a `.template` archive with a fresh document identifier. */
  openTemplateBytes(bytes) {
    this.assertOpen();
    this.assertDocumentBounds(bytes, "pgx2_open_template_bytes");
    this.mod.syncHostClock();
    const ptr = this.mod.allocAndCopy(bytes);
    try {
      const rc = this.mod.exports.pgx2_open_template_bytes(this.handle, ptr, bytes.byteLength);
      this.checkRc(rc, "pgx2_open_template_bytes");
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

  /** Returns per-page pt dimensions, margins, parity, and facing-spread slots. */
  getPagesLayout() {
    this.assertOpen();
    this.mod.syncHostClock();
    const len = this.checkRc(
      this.mod.exports.pgx2_get_pages_layout_json(this.handle),
      "pgx2_get_pages_layout_json"
    );
    return this.readLastOutJson(len);
  }

  /**
   * Render a page to Zero-Copy RGBA8 pixels directly inside WebAssembly.Memory.
   * Supports exact arbitrary DPIs (36..600) for crisp HiDPI and zoom rendering.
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

  /**
   * Render a page at an exact floating-point DPI to Zero-Copy RGBA8 pixels directly inside
   * WebAssembly.Memory (bounded Fail-Closed to finite `1.0..=600.0` DPI and the 64 MiB transfer cap).
   * Eliminates integer-DPI rounding blur on Retina / fractional-DPR displays.
   */
  renderPageRgbaExactDpiZeroCopy(pageIndex = 0, dpi = 96) {
    this.assertOpen();
    const exactDpi = Number(dpi);
    if (!Number.isFinite(exactDpi) || exactDpi < 1 || exactDpi > 600) {
      throw new RangeError(`renderPageRgbaExactDpiZeroCopy rejected invalid DPI: ${dpi}`);
    }
    this.mod.syncHostClock();
    const ex = this.mod.exports;
    const fn = ex.pgx2_render_page_rgba_exact_dpi || ex.render_page_scene_rgba_exact_dpi;
    if (typeof fn !== "function") {
      throw new Error("WASM module missing pgx2_render_page_rgba_exact_dpi export");
    }
    this.checkRc(
      fn(this.handle, pageIndex >>> 0, exactDpi),
      "pgx2_render_page_rgba_exact_dpi"
    );
    const ptr = ex.pgx2_last_rgba_ptr(this.handle);
    const byteLength = ex.pgx2_last_rgba_len(this.handle);
    const width = ex.pgx2_last_rgba_width(this.handle);
    const height = ex.pgx2_last_rgba_height(this.handle);
    const rgba = new Uint8ClampedArray(this.mod.memory.buffer, ptr, byteLength);
    return { width, height, ptr, byteLength, rgba };
  }

  /** Render a page at an exact floating-point DPI and return an owned copy of its RGBA8 buffer. */
  renderPageRgbaExactDpi(pageIndex = 0, dpi = 96) {
    const view = this.renderPageRgbaExactDpiZeroCopy(pageIndex, dpi);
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
    const len = this.checkRc(
      this.mod.exports.pgx2_render_pgxw(this.handle, pageIndex >>> 0, dpi >>> 0),
      "pgx2_render_pgxw"
    );
    return this.readLastOutBytes(len);
  }

  /** Hit-test a page coordinate in points `(xPt, yPt)`. */
  hitTest(pageIndex, xPt, yPt) {
    this.assertOpen();
    this.mod.syncHostClock();
    const len = this.checkRc(
      this.mod.exports.pgx2_hit_test_json(this.handle, pageIndex >>> 0, Number(xPt), Number(yPt)),
      "pgx2_hit_test_json"
    );
    return this.readLastOutJson(len);
  }

  /** Compute multi-line selection highlight rectangles in CSS pixels at exact `dpi`. */
  getSelectionRects(startUtf16, endUtf16, dpi = 96) {
    this.assertOpen();
    this.mod.syncHostClock();
    const len = this.checkRc(
      this.mod.exports.pgx2_get_selection_rects_json(
        this.handle,
        startUtf16 >>> 0,
        endUtf16 >>> 0,
        dpi >>> 0
      ),
      "pgx2_get_selection_rects_json"
    );
    return this.readLastOutJson(len);
  }

  /** Read a UTF-16 range `[start, end)` from body text as a JavaScript string. */
  readUtf16Range(start, end) {
    this.assertOpen();
    const len = this.checkRc(
      this.mod.exports.pgx2_read_utf16_range(this.handle, start >>> 0, end >>> 0),
      "pgx2_read_utf16_range"
    );
    return textDecoder.decode(this.readLastOutBytes(len));
  }

  /** Replace a UTF-16 code-unit range `[start, end)` with `text`. */
  replaceUtf16(start, end, text) {
    this.assertOpen();
    this.withUtf8Arg(text, (ptr, len) => {
      const rc = this.mod.exports.pgx2_edit_replace_utf16(
        this.handle,
        start >>> 0,
        end >>> 0,
        ptr,
        len
      );
      this.checkRc(rc, "pgx2_edit_replace_utf16");
    });
  }

  /** Type coalesced characters at UTF-16 `offset`. */
  typeCoalescedUtf16(offset, text) {
    this.assertOpen();
    this.withUtf8Arg(text, (ptr, len) => {
      const rc = this.mod.exports.pgx2_type_coalesced_utf16(this.handle, offset >>> 0, ptr, len);
      this.checkRc(rc, "pgx2_type_coalesced_utf16");
    });
  }

  /** Update (`active=true`) or commit (`active=false`) an IME composition span; returns new caret UTF-16 offset. */
  setImeComposition(active, start, end, text) {
    this.assertOpen();
    return this.withUtf8Arg(text, (ptr, len) => {
      const rc = this.mod.exports.pgx2_set_ime_composition(
        this.handle,
        active ? 1 : 0,
        start >>> 0,
        end >>> 0,
        ptr,
        len
      );
      return this.checkRc(rc, "pgx2_set_ime_composition");
    });
  }

  /** Search body text for `query`, returning UTF-16 ranges, page indices, and bounding rects. */
  findText(query, caseSensitive = false) {
    this.assertOpen();
    this.mod.syncHostClock();
    return this.withUtf8Arg(String(query ?? ""), (ptr, len) => {
      const outLen = this.checkRc(
        this.mod.exports.pgx2_find_text_json(this.handle, ptr, len, caseSensitive ? 1 : 0),
        "pgx2_find_text_json"
      );
      return this.readLastOutJson(outLen);
    });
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
    const len = this.checkRc(this.mod.exports.pgx2_export_pdf(this.handle), "pgx2_export_pdf");
    return this.readLastOutBytes(len);
  }

  exportPages() {
    this.assertOpen();
    const len = this.checkRc(this.mod.exports.pgx2_save_pages(this.handle), "pgx2_save_pages");
    return this.readLastOutBytes(len);
  }

  saveEncryptedPages(password, passwordHint = "") {
    this.assertOpen();
    this.mod.seedHostEntropy();
    const pwBytes = textEncoder.encode(String(password ?? ""));
    const hintBytes = textEncoder.encode(String(passwordHint ?? ""));
    const pwPtr = this.mod.allocAndCopy(pwBytes);
    const hintPtr = this.mod.allocAndCopy(hintBytes);
    try {
      const len = this.checkRc(
        this.mod.exports.pgx2_save_encrypted_pages(
          this.handle,
          pwPtr,
          pwBytes.byteLength,
          hintPtr,
          hintBytes.byteLength
        ),
        "pgx2_save_encrypted_pages"
      );
      return this.readLastOutBytes(len);
    } finally {
      if (pwPtr && pwBytes.byteLength > 0) {
        new Uint8Array(this.mod.memory.buffer, pwPtr, pwBytes.byteLength).fill(0);
      }
      pwBytes.fill(0);
      this.mod.exports.pgx2_dealloc(hintPtr, hintBytes.byteLength);
      this.mod.exports.pgx2_dealloc(pwPtr, pwBytes.byteLength);
    }
  }

  exportDocx() {
    this.assertOpen();
    const len = this.checkRc(this.mod.exports.pgx2_export_docx(this.handle), "pgx2_export_docx");
    return this.readLastOutBytes(len);
  }

  exportHtml() {
    this.assertOpen();
    const len = this.checkRc(this.mod.exports.pgx2_export_html(this.handle), "pgx2_export_html");
    return this.readLastOutBytes(len);
  }

  exportEpub() {
    this.assertOpen();
    const len = this.checkRc(this.mod.exports.pgx2_export_epub(this.handle), "pgx2_export_epub");
    return this.readLastOutBytes(len);
  }

  exportMarkdown() {
    this.assertOpen();
    const len = this.checkRc(
      this.mod.exports.pgx2_export_markdown(this.handle),
      "pgx2_export_markdown"
    );
    return textDecoder.decode(this.readLastOutBytes(len));
  }

  exportPng(pageIndex = 0, dpi = 96) {
    this.assertOpen();
    const len = this.checkRc(
      this.mod.exports.pgx2_export_png(this.handle, pageIndex >>> 0, dpi >>> 0),
      "pgx2_export_png"
    );
    return this.readLastOutBytes(len);
  }

  importDocx(bytes) {
    this.assertOpen();
    this.assertDocumentBounds(bytes, "pgx2_import_docx");
    const ptr = this.mod.allocAndCopy(bytes);
    try {
      const pageCount = this.checkRc(
        this.mod.exports.pgx2_import_docx(this.handle, ptr, bytes.byteLength),
        "pgx2_import_docx"
      );
      return { pageCount };
    } finally {
      this.mod.exports.pgx2_dealloc(ptr, bytes.byteLength);
    }
  }

  importHtml(html) {
    this.assertOpen();
    return this.withUtf8Arg(String(html ?? ""), (ptr, len) => {
      const pageCount = this.checkRc(
        this.mod.exports.pgx2_import_html(this.handle, ptr, len),
        "pgx2_import_html"
      );
      return { pageCount };
    });
  }

  importEpub(bytes) {
    this.assertOpen();
    this.assertDocumentBounds(bytes, "pgx2_import_epub");
    const ptr = this.mod.allocAndCopy(bytes);
    try {
      const pageCount = this.checkRc(
        this.mod.exports.pgx2_import_epub(this.handle, ptr, bytes.byteLength),
        "pgx2_import_epub"
      );
      return { pageCount };
    } finally {
      this.mod.exports.pgx2_dealloc(ptr, bytes.byteLength);
    }
  }

  verifyBytes(bytes) {
    return this.mod.verifyBytes(bytes);
  }

  inspectBytes(bytes) {
    return this.mod.inspectBytes(bytes);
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
    const offArg = typeof utf16Offset === "number" && utf16Offset >= 0 ? utf16Offset | 0 : -1;
    const len = this.checkRc(
      this.mod.exports.pgx2_get_caret_rect_json(this.handle, offArg, dpi >>> 0),
      "pgx2_get_caret_rect_json"
    );
    return this.readLastOutJson(len);
  }

  /**
   * Read a range of body paragraphs `[start, start + count)` for host office shell Copilot RPCs.
   * @param {number} [start]
   * @param {number} [count]
   */
  readParagraphRange(start = 0, count = 20) {
    this.assertOpen();
    const len = this.checkRc(
      this.mod.exports.pgx2_read_paragraph_range_json(this.handle, start >>> 0, count >>> 0),
      "pgx2_read_paragraph_range_json"
    );
    return this.readLastOutJson(len);
  }

  /**
   * Apply structured Copilot edits (`{ edits: [{ paragraphIndex, text } | { startUtf16, endUtf16, text }] }`).
   * @param {unknown} payload
   */
  applyCopilotEdits(payload) {
    this.assertOpen();
    const jsonStr = typeof payload === "string" ? payload : JSON.stringify(payload);
    return this.withUtf8Arg(jsonStr, (ptr, len) => {
      const outLen = this.checkRc(
        this.mod.exports.pgx2_apply_copilot_edits(this.handle, ptr, len),
        "pgx2_apply_copilot_edits"
      );
      return this.readLastOutJson(outLen);
    });
  }

  /** Retrieve comprehensive document metadata for Format & Document inspectors. */
  getDocumentMetadata() {
    this.assertOpen();
    this.mod.syncHostClock();
    const len = this.checkRc(
      this.mod.exports.pgx2_get_document_metadata_json(this.handle),
      "pgx2_get_document_metadata_json"
    );
    return this.readLastOutJson(len);
  }

  /** Retrieve active character and paragraph style at `[startUtf16, endUtf16)`. */
  getSelectionStyle(startUtf16 = 0, endUtf16 = startUtf16) {
    this.assertOpen();
    const len = this.checkRc(
      this.mod.exports.pgx2_get_selection_style_json(
        this.handle,
        startUtf16 >>> 0,
        endUtf16 >>> 0
      ),
      "pgx2_get_selection_style_json"
    );
    return this.readLastOutJson(len);
  }

  /** Apply character formatting over `[startUtf16, endUtf16)`. */
  applyCharacterStyle(spec) {
    this.assertOpen();
    const jsonStr = typeof spec === "string" ? spec : JSON.stringify(spec);
    this.withUtf8Arg(jsonStr, (ptr, len) => {
      this.checkRc(
        this.mod.exports.pgx2_apply_character_style_json(this.handle, ptr, len),
        "pgx2_apply_character_style_json"
      );
    });
  }

  /** Apply paragraph formatting (alignment, spacing, indents, columns). */
  setParagraphStyle(spec) {
    this.assertOpen();
    const jsonStr = typeof spec === "string" ? spec : JSON.stringify(spec);
    this.withUtf8Arg(jsonStr, (ptr, len) => {
      this.checkRc(
        this.mod.exports.pgx2_set_paragraph_style_json(this.handle, ptr, len),
        "pgx2_set_paragraph_style_json"
      );
    });
  }

  /** Update document page setup (paper size, orientation, margins, headers/footers, facing pages, mode). */
  setPageSetup(spec) {
    this.assertOpen();
    const jsonStr = typeof spec === "string" ? spec : JSON.stringify(spec);
    this.withUtf8Arg(jsonStr, (ptr, len) => {
      this.checkRc(
        this.mod.exports.pgx2_set_page_setup_json(this.handle, ptr, len),
        "pgx2_set_page_setup_json"
      );
    });
  }

  /** Mutate a single table cell `{ tableIndex, row, col, text|number|bool, align?, bold?, shaded? }`. */
  mutateTableCell(spec) {
    this.assertOpen();
    const jsonStr = typeof spec === "string" ? spec : JSON.stringify(spec);
    this.withUtf8Arg(jsonStr, (ptr, len) => {
      this.checkRc(
        this.mod.exports.pgx2_mutate_table_cell_json(this.handle, ptr, len),
        "pgx2_mutate_table_cell_json"
      );
    });
  }

  /** Insert a footnote at UTF-16 `offset`. */
  insertFootnote(offset, text) {
    this.assertOpen();
    return this.withUtf8Arg(String(text ?? ""), (ptr, len) => {
      return this.checkRc(
        this.mod.exports.pgx2_insert_footnote(this.handle, offset >>> 0, ptr, len),
        "pgx2_insert_footnote"
      );
    });
  }

  /** Delete a footnote anchor at UTF-16 `offset`. */
  deleteFootnote(offset) {
    this.assertOpen();
    this.checkRc(
      this.mod.exports.pgx2_delete_footnote(this.handle, offset >>> 0),
      "pgx2_delete_footnote"
    );
  }

  /** Insert a hyperlink over `[start, end)`. */
  insertHyperlink(start, end, url) {
    this.assertOpen();
    return this.withUtf8Arg(String(url ?? ""), (ptr, len) => {
      return this.checkRc(
        this.mod.exports.pgx2_insert_hyperlink(this.handle, start >>> 0, end >>> 0, ptr, len),
        "pgx2_insert_hyperlink"
      );
    });
  }

  /** Insert a Table of Contents block (`scope`: `0`=document, `1`=section, `2`=to next TOC). */
  insertToc(title = "Table of Contents", scope = 0) {
    this.assertOpen();
    return this.withUtf8Arg(String(title ?? "Table of Contents"), (ptr, len) => {
      return this.checkRc(
        this.mod.exports.pgx2_insert_toc(this.handle, ptr, len, scope >>> 0),
        "pgx2_insert_toc"
      );
    });
  }

  /** Accept (`accept=true`) or reject (`accept=false`) all tracked changes; returns resolved count. */
  resolveTrackedChanges(accept = true) {
    this.assertOpen();
    return this.checkRc(
      this.mod.exports.pgx2_resolve_tracked_changes(this.handle, accept ? 1 : 0),
      "pgx2_resolve_tracked_changes"
    );
  }

  getState() {
    this.assertOpen();
    const len = this.checkRc(
      this.mod.exports.pgx2_get_state_json(this.handle),
      "pgx2_get_state_json"
    );
    return this.readLastOutJson(len);
  }

  free() {
    if (!this.closed) {
      this.closed = true;
      this.mod.exports.pgx2_session_free(this.handle);
    }
  }
}
