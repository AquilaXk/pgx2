/**
 * Host Office Shell Sandbox Embed Protocol (pgx2-connect / MessagePort RPC) — ESM Runtime.
 */

import { HostFontsBridge } from "./host-fonts.js";

export const PGX2_EMBED_PROTOCOL_VERSION = 1;
export const PGX2_MAX_FILE_BYTES = 64 * 1024 * 1024; // 64 MiB

export const PGX2_DEFAULT_CAPABILITIES = Object.freeze([
  "transferable-array-buffer",
  "host-fonts-v1",
  "document-change-events-v1",
  "zero-copy-rgba8",
  "pgxw-canvas2d",
  "webgpu-renderer",
  "copilot-edits-v1",
  "export-pages",
  "export-pdf",
  "export-docx",
  "export-html",
  "export-epub",
  "export-markdown",
  "export-png",
  "encrypted-iwpv2",
]);

/**
 * Validates whether a postMessage parent origin is usable for host office shell embedding.
 * @param {string} origin
 */
export function isUsableParentOrigin(origin) {
  if (typeof origin !== "string" || !origin || origin === "null") {
    return false;
  }
  try {
    const parsed = new URL(origin);
    return (
      parsed.protocol === "https:" ||
      parsed.protocol === "http:" ||
      parsed.protocol === "tauri:" ||
      parsed.protocol === "app:"
    );
  } catch {
    return false;
  }
}

export class Pgx2EmbedBridge {
  /** @param {import('./protocol.d.ts').Pgx2EmbedBridgeOptions} opts */
  constructor(opts) {
    this.runtime = opts.runtime;
    this.opts = opts;
    /** @type {MessagePort | null} */
    this.port = null;
    /** @type {HostFontsBridge | null} */
    this.hostFonts = null;
    this.hostFontsEnabled = false;
    this.sessionId = "";
    this.savedRevision = 0;
    this.revision = 0;
    this.fileName = "Untitled.pages";
    this.chromeState = { toolbar: true, sidebar: false, statusbar: true };
    this.shellContext = {};
    this.dragOver = false;
  }

  getHostFontsBridge() {
    return this.hostFonts;
  }

  isHostFontsEnabled() {
    return this.hostFontsEnabled;
  }

  /**
   * @param {MessagePort} port
   * @param {string} sessionId
   */
  attachPort(port, sessionId) {
    this.port = port;
    this.sessionId = sessionId;
    this.hostFonts = new HostFontsBridge(port);
    port.onmessage = (ev) => {
      void this.handleMessage(ev.data);
    };
    if (typeof port.start === "function") {
      port.start();
    }
    this.emitEvent("ready", {
      version: PGX2_EMBED_PROTOCOL_VERSION,
      sessionId: this.sessionId,
      capabilities: [...PGX2_DEFAULT_CAPABILITIES],
    });
  }

  /** @param {string[]} [requestedFamilies] */
  async syncHostFonts(requestedFamilies) {
    if (!this.hostFonts || typeof this.runtime.registerFontBytes !== "function") {
      return [];
    }
    const faces = await this.hostFonts.listFonts();
    const wanted =
      requestedFamilies && requestedFamilies.length > 0
        ? faces.filter((f) => requestedFamilies.includes(f.family))
        : faces;
    const loaded = [];
    for (const face of wanted) {
      await this.hostFonts.loadAndRegister(this.runtime, face.family, face.faceIndex ?? 0);
      loaded.push(face.family);
    }
    if (loaded.length > 0 && this.opts.onHostFontsChanged) {
      this.opts.onHostFontsChanged(loaded);
    }
    return loaded;
  }

  /**
   * @param {import('./protocol.d.ts').Pgx2EmbedEvent['event']} event
   * @param {Record<string, unknown>} [payload]
   * @param {Transferable[]} [transfer]
   */
  emitEvent(event, payload, transfer) {
    if (!this.port) return;
    const msg = { type: "pgx2-event", event, payload };
    if (transfer && transfer.length > 0) {
      this.port.postMessage(msg, transfer);
    } else {
      this.port.postMessage(msg);
    }
  }

  /** @param {string} reason @param {boolean} [notifyLocal] */
  emitDocumentChanged(reason, notifyLocal = false) {
    this.revision += 1;
    const state = this.computeDocumentState();
    this.emitEvent("document-changed", { reason, ...state });
    if (notifyLocal && this.opts.onDocumentChanged) {
      this.opts.onDocumentChanged(reason, state);
    }
  }

  /**
   * @param {string} shortcut
   * @param {Record<string, unknown>} [meta]
   */
  emitShellShortcut(shortcut, meta) {
    this.emitEvent("shell_shortcut", { shortcut, ...(meta || {}) });
  }

  /**
   * @param {string} command
   * @param {Record<string, unknown>} [args]
   */
  emitShellCommand(command, args) {
    this.emitEvent("shell_command", { command, args: args || {} });
  }

  computeDocumentState() {
    const raw = this.runtime.getState();
    return {
      ...raw,
      revision: this.revision,
      dirty: this.revision !== this.savedRevision,
      fileName: this.fileName,
    };
  }

  /** @param {unknown} data */
  async handleMessage(data) {
    if (!data || typeof data !== "object") return;
    if (this.hostFonts && this.hostFonts.handleHostMessage(data)) {
      return;
    }
    const req = /** @type {Record<string, unknown>} */ (data);
    if (req.type !== "pgx2-request" || typeof req.id !== "string" || typeof req.method !== "string") {
      return;
    }
    try {
      const { result, transfer } = await this.dispatch(
        req.method,
        /** @type {Record<string, unknown>} */ (req.params || {})
      );
      const reply = { type: "pgx2-response", id: req.id, ok: true, result };
      if (this.port) {
        if (transfer.length > 0) {
          this.port.postMessage(reply, transfer);
        } else {
          this.port.postMessage(reply);
        }
      }
    } catch (err) {
      const message = err instanceof Error ? err.message : String(err);
      const code =
        err && typeof err === "object" && "code" in err && typeof err.code === "string"
          ? err.code
          : "PGX2_EMBED_ERROR";
      if (this.port) {
        this.port.postMessage({
          type: "pgx2-response",
          id: req.id,
          ok: false,
          error: { code, message },
        });
      }
    }
  }

  /**
   * @param {string} method
   * @param {Record<string, unknown>} params
   */
  async dispatch(method, params) {
    switch (method) {
      case "ready":
        return {
          result: {
            version: PGX2_EMBED_PROTOCOL_VERSION,
            sessionId: this.sessionId,
            capabilities: [...PGX2_DEFAULT_CAPABILITIES],
          },
          transfer: [],
        };

      case "loadFile": {
        const rawBuf = params.bytes ?? params.buffer;
        let view;
        if (rawBuf instanceof ArrayBuffer) {
          view = new Uint8Array(rawBuf);
        } else if (ArrayBuffer.isView(rawBuf)) {
          view = new Uint8Array(rawBuf.buffer, rawBuf.byteOffset, rawBuf.byteLength);
        } else {
          throw Object.assign(new Error("loadFile requires ArrayBuffer or Uint8Array"), {
            code: "PGX2_INVALID_BYTES",
          });
        }
        if (view.byteLength === 0 || view.byteLength > PGX2_MAX_FILE_BYTES) {
          throw Object.assign(
            new Error(`loadFile payload size ${view.byteLength} exceeds 64 MiB limit or is empty`),
            { code: "PGX2_FILE_TOO_LARGE" }
          );
        }
        const info = this.runtime.openBytes(view);
        this.fileName = typeof params.fileName === "string" ? params.fileName : "Document.pages";
        this.revision += 1;
        this.savedRevision = this.revision;
        const state = this.computeDocumentState();
        this.emitEvent("document-changed", { reason: "loadFile", ...state });
        if (this.opts.onDocumentChanged) this.opts.onDocumentChanged("loadFile", state);
        return { result: { ...state, pageCount: info.pageCount }, transfer: [] };
      }

      case "createBlankDocument": {
        this.runtime.createBlank();
        this.fileName = typeof params.fileName === "string" ? params.fileName : "Untitled.pages";
        this.revision += 1;
        this.savedRevision = this.revision;
        const state = this.computeDocumentState();
        this.emitEvent("document-changed", { reason: "createBlankDocument", ...state });
        if (this.opts.onDocumentChanged) this.opts.onDocumentChanged("createBlankDocument", state);
        return { result: state, transfer: [] };
      }

      case "exportPages": {
        const bytes = this.runtime.exportPages();
        const copy = bytes.slice().buffer;
        return { result: { bytes: copy, mime: "application/vnd.apple.pages" }, transfer: [copy] };
      }

      case "exportPdf": {
        const bytes = this.runtime.exportPdf();
        const copy = bytes.slice().buffer;
        return { result: { bytes: copy, mime: "application/pdf" }, transfer: [copy] };
      }

      case "exportDocx": {
        const bytes = this.runtime.exportDocx();
        const copy = bytes.slice().buffer;
        return {
          result: {
            bytes: copy,
            mime: "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
          },
          transfer: [copy],
        };
      }

      case "exportHtml": {
        const bytes = this.runtime.exportHtml();
        const copy = bytes.slice().buffer;
        return { result: { bytes: copy, mime: "text/html; charset=utf-8" }, transfer: [copy] };
      }

      case "exportEpub": {
        if (typeof this.runtime.exportEpub !== "function") {
          throw Object.assign(new Error("Runtime does not support exportEpub"), {
            code: "PGX2_METHOD_NOT_FOUND",
          });
        }
        const bytes = this.runtime.exportEpub();
        const copy = bytes.slice().buffer;
        return { result: { bytes: copy, mime: "application/epub+zip" }, transfer: [copy] };
      }

      case "exportMarkdown": {
        if (typeof this.runtime.exportMarkdown !== "function") {
          throw Object.assign(new Error("Runtime does not support exportMarkdown"), {
            code: "PGX2_METHOD_NOT_FOUND",
          });
        }
        const markdown = this.runtime.exportMarkdown();
        return { result: { markdown, mime: "text/markdown; charset=utf-8" }, transfer: [] };
      }

      case "exportPng": {
        if (typeof this.runtime.exportPng !== "function") {
          throw Object.assign(new Error("Runtime does not support exportPng"), {
            code: "PGX2_METHOD_NOT_FOUND",
          });
        }
        const pageIndex = typeof params.pageIndex === "number" ? Math.max(0, Math.floor(params.pageIndex)) : 0;
        const dpi = typeof params.dpi === "number" ? Math.max(36, Math.min(600, params.dpi)) : 96;
        const bytes = this.runtime.exportPng(pageIndex, dpi);
        const copy = bytes.slice().buffer;
        return { result: { bytes: copy, mime: "image/png", pageIndex, dpi }, transfer: [copy] };
      }

      case "inspectFile": {
        const rawBuf = params.bytes ?? params.buffer;
        const view =
          rawBuf instanceof ArrayBuffer
            ? new Uint8Array(rawBuf)
            : ArrayBuffer.isView(rawBuf)
              ? new Uint8Array(rawBuf.buffer, rawBuf.byteOffset, rawBuf.byteLength)
              : null;
        if (!view || view.byteLength === 0 || view.byteLength > PGX2_MAX_FILE_BYTES) {
          return {
            result: { valid: false, encrypted: false, formatKind: "invalid", passwordHint: null },
            transfer: [],
          };
        }
        const info =
          typeof this.runtime.inspectBytes === "function"
            ? this.runtime.inspectBytes(view)
            : { valid: this.runtime.verifyBytes(view), encrypted: false, formatKind: "unknown", passwordHint: null };
        return { result: info, transfer: [] };
      }

      case "openEncryptedFile": {
        if (typeof this.runtime.openBytesWithPassword !== "function") {
          throw Object.assign(new Error("Runtime does not support openBytesWithPassword"), {
            code: "PGX2_METHOD_NOT_FOUND",
          });
        }
        const rawBuf = params.bytes ?? params.buffer;
        const view =
          rawBuf instanceof ArrayBuffer
            ? new Uint8Array(rawBuf)
            : ArrayBuffer.isView(rawBuf)
              ? new Uint8Array(rawBuf.buffer, rawBuf.byteOffset, rawBuf.byteLength)
              : null;
        if (!view || view.byteLength === 0 || view.byteLength > PGX2_MAX_FILE_BYTES) {
          throw Object.assign(new Error("openEncryptedFile requires valid bytes <= 64 MiB"), {
            code: "PGX2_FILE_TOO_LARGE",
          });
        }
        const password = String(params.password ?? "");
        const info = this.runtime.openBytesWithPassword(view, password);
        this.fileName = typeof params.fileName === "string" ? params.fileName : "Document.pages";
        this.revision += 1;
        this.savedRevision = this.revision;
        const state = this.computeDocumentState();
        this.emitEvent("document-changed", { reason: "openEncryptedFile", ...state });
        if (this.opts.onDocumentChanged) this.opts.onDocumentChanged("openEncryptedFile", state);
        return { result: { ...state, pageCount: info.pageCount }, transfer: [] };
      }

      case "verifyBytes": {
        const rawBuf = params.bytes ?? params.buffer;
        const view =
          rawBuf instanceof ArrayBuffer
            ? new Uint8Array(rawBuf)
            : ArrayBuffer.isView(rawBuf)
              ? new Uint8Array(rawBuf.buffer, rawBuf.byteOffset, rawBuf.byteLength)
              : null;
        if (!view || view.byteLength > PGX2_MAX_FILE_BYTES) {
          return { result: { valid: false, reason: "invalid_or_oversized" }, transfer: [] };
        }
        const valid = this.runtime.verifyBytes(view);
        return { result: { valid }, transfer: [] };
      }

      case "getDocumentState":
        return { result: this.computeDocumentState(), transfer: [] };

      case "notifySaved": {
        if (typeof params.fileName === "string") {
          this.fileName = params.fileName;
        }
        this.savedRevision = this.revision;
        return { result: this.computeDocumentState(), transfer: [] };
      }

      case "getPrintPages": {
        const dpi = typeof params.dpi === "number" ? Math.max(72, Math.min(300, params.dpi)) : 144;
        const count = this.runtime.getState().pageCount;
        const pages = [];
        const transfer = [];
        for (let i = 0; i < count; i += 1) {
          const frame = this.runtime.renderPageRgba(i, dpi);
          const buf = frame.rgba.slice().buffer;
          transfer.push(buf);
          pages.push({ pageIndex: i, widthPx: frame.width, heightPx: frame.height, dpi, rgba: buf });
        }
        return { result: { pages }, transfer };
      }

      case "chrome.set": {
        this.chromeState = { ...this.chromeState, ...params };
        if (this.opts.onChromeSet) this.opts.onChromeSet(this.chromeState);
        return { result: { chrome: this.chromeState }, transfer: [] };
      }

      case "automation.execute": {
        const action = String(params.action || "");
        if (action === "replaceUtf16") {
          this.runtime.replaceUtf16(
            Number(params.start || 0),
            Number(params.end || 0),
            String(params.text || "")
          );
          this.emitDocumentChanged("automation.replaceUtf16", true);
          return { result: { ok: true, state: this.computeDocumentState() }, transfer: [] };
        }
        if (action === "setCaretUtf16" && typeof this.runtime.setCaretUtf16 === "function") {
          this.runtime.setCaretUtf16(Number(params.offset || 0));
          const rect = this.runtime.getCaretRect(-1, Number(params.dpi || 96));
          this.emitEvent("caret-changed", { ...rect });
          return { result: { ok: true, caret: rect }, transfer: [] };
        }
        if (action === "undo") {
          this.runtime.undo();
          this.emitDocumentChanged("automation.undo", true);
          return { result: { ok: true, state: this.computeDocumentState() }, transfer: [] };
        }
        if (action === "redo") {
          this.runtime.redo();
          this.emitDocumentChanged("automation.redo", true);
          return { result: { ok: true, state: this.computeDocumentState() }, transfer: [] };
        }
        throw Object.assign(new Error(`Unknown automation action '${action}'`), {
          code: "PGX2_UNKNOWN_AUTOMATION",
        });
      }

      case "setShellContext": {
        this.shellContext = { ...this.shellContext, ...params };
        if (this.opts.onShellContext) this.opts.onShellContext(this.shellContext);
        return { result: { context: this.shellContext }, transfer: [] };
      }

      case "setDragOver": {
        this.dragOver = Boolean(params.active);
        if (this.opts.onDragOver) this.opts.onDragOver(this.dragOver);
        return { result: { active: this.dragOver }, transfer: [] };
      }

      case "getCaretRect": {
        const offset = typeof params.utf16Offset === "number" ? params.utf16Offset : -1;
        const dpi = typeof params.dpi === "number" ? Math.max(36, Math.min(300, params.dpi)) : 96;
        const rect = this.runtime.getCaretRect(offset, dpi);
        return { result: rect, transfer: [] };
      }

      case "readParagraphRange": {
        const start = typeof params.start === "number" ? Math.max(0, Math.floor(params.start)) : 0;
        const count = typeof params.count === "number" ? Math.max(1, Math.floor(params.count)) : 20;
        const range = this.runtime.readParagraphRange(start, count);
        return { result: range, transfer: [] };
      }

      case "applyCopilotEdits": {
        const editsPayload = Array.isArray(params.edits) ? { edits: params.edits } : params;
        const summary = this.runtime.applyCopilotEdits(editsPayload);
        if (summary.applied > 0) {
          this.emitDocumentChanged("applyCopilotEdits", true);
        }
        return { result: { ...summary, state: this.computeDocumentState() }, transfer: [] };
      }

      case "findText": {
        if (typeof this.runtime.findText !== "function") {
          throw Object.assign(new Error("Runtime does not support findText"), {
            code: "PGX2_METHOD_NOT_FOUND",
          });
        }
        const query = String(params.query ?? "");
        const caseSensitive = params.caseSensitive === true;
        return { result: this.runtime.findText(query, caseSensitive), transfer: [] };
      }

      case "hitTest": {
        if (typeof this.runtime.hitTest !== "function") {
          throw Object.assign(new Error("Runtime does not support hitTest"), {
            code: "PGX2_METHOD_NOT_FOUND",
          });
        }
        return {
          result: this.runtime.hitTest(
            Number(params.pageIndex || 0),
            Number(params.xPt || 0),
            Number(params.yPt || 0)
          ),
          transfer: [],
        };
      }

      case "getSelectionRects": {
        if (typeof this.runtime.getSelectionRects !== "function") {
          throw Object.assign(new Error("Runtime does not support getSelectionRects"), {
            code: "PGX2_METHOD_NOT_FOUND",
          });
        }
        return {
          result: this.runtime.getSelectionRects(
            Number(params.startUtf16 || 0),
            Number(params.endUtf16 || 0),
            Number(params.dpi || 96)
          ),
          transfer: [],
        };
      }

      case "formatSelection": {
        if (params.character && typeof this.runtime.applyCharacterStyle === "function") {
          this.runtime.applyCharacterStyle(params.character);
        }
        if (params.paragraph && typeof this.runtime.setParagraphStyle === "function") {
          this.runtime.setParagraphStyle(params.paragraph);
        }
        this.emitDocumentChanged("formatSelection", true);
        return { result: { ok: true, state: this.computeDocumentState() }, transfer: [] };
      }

      case "enableHostFonts": {
        this.hostFontsEnabled = params.enabled !== false;
        const families = Array.isArray(params.families)
          ? params.families.map((f) => String(f))
          : undefined;
        let synced = [];
        if (this.hostFontsEnabled && params.sync === true) {
          synced = await this.syncHostFonts(families);
        }
        return {
          result: { enabled: this.hostFontsEnabled, protocol: "host-fonts-v1", synced },
          transfer: [],
        };
      }

      case "hostFontsReply": {
        const handled = this.hostFonts
          ? this.hostFonts.handleHostMessage({ reason: "shell_fonts", ...params })
          : false;
        return { result: { handled }, transfer: [] };
      }

      case "shell_shortcut": {
        const shortcut = String(params.shortcut || "");
        this.emitShellShortcut(shortcut, params);
        return { result: { handled: true, shortcut }, transfer: [] };
      }

      case "shell_command": {
        const command = String(params.command || "");
        const out = this.opts.onShellCommand ? this.opts.onShellCommand(command, params) : null;
        return { result: { handled: true, command, output: out ?? null }, transfer: [] };
      }

      default:
        throw Object.assign(new Error(`Unsupported RPC method '${String(method)}'`), {
          code: "PGX2_METHOD_NOT_FOUND",
        });
    }
  }
}

/**
 * @param {Pgx2EmbedBridge} bridge
 * @param {{ allowOpaqueOrigin?: boolean }} [options]
 */
export function installWindowEmbedHandshake(bridge, options) {
  const allowOpaque = options?.allowOpaqueOrigin === true;
  /** @param {MessageEvent} ev */
  const listener = (ev) => {
    if (!allowOpaque && !isUsableParentOrigin(ev.origin)) {
      return;
    }
    const data = ev.data;
    if (!data || typeof data !== "object" || data.type !== "pgx2-connect" || data.version !== PGX2_EMBED_PROTOCOL_VERSION) {
      return;
    }
    const port = ev.ports && ev.ports[0];
    if (!port) return;
    bridge.attachPort(port, String(data.sessionId || "default"));
  };
  if (typeof globalThis.addEventListener === "function") {
    globalThis.addEventListener("message", listener);
    return () => globalThis.removeEventListener("message", listener);
  }
  return () => {};
}
