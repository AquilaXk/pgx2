/**
 * Host Office Shell Sandbox Embed Protocol (pgx2-connect / MessagePort RPC).
 * Supports opaque-origin <iframe sandbox="allow-scripts allow-modals"> hosting
 * with zero-copy Transferable ArrayBuffer (<= 64 MiB), host-fonts-v1,
 * Copilot paragraph read/edit RPCs, real layout caret geometry,
 * shell shortcut/command delegation, and document-change-events-v1.
 */

import { HostFontsBridge } from "./host-fonts.js";

export const PGX2_EMBED_PROTOCOL_VERSION = 1 as const;
export const PGX2_MAX_FILE_BYTES = 64 * 1024 * 1024; // 64 MiB

export type Pgx2EmbedCapability =
  | "transferable-array-buffer"
  | "host-fonts-v1"
  | "document-change-events-v1"
  | "zero-copy-rgba8"
  | "pgxw-canvas2d"
  | "webgpu-renderer"
  | "copilot-edits-v1"
  | "export-pages"
  | "export-pdf"
  | "export-docx"
  | "export-html"
  | "export-epub"
  | "export-markdown"
  | "export-png"
  | "encrypted-iwpv2";

export const PGX2_DEFAULT_CAPABILITIES: readonly Pgx2EmbedCapability[] = [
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
];

/**
 * Validates whether a postMessage parent origin is usable for host office shell embedding.
 * Permits http:, https:, tauri:, and app: origins; rejects null, opaque, file:, javascript:, and data:.
 */
export function isUsableParentOrigin(origin: string): boolean {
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

export interface Pgx2ConnectMessage {
  type: "pgx2-connect";
  version: 1;
  sessionId: string;
  capabilities?: string[];
}

export interface Pgx2RpcRequest {
  type: "pgx2-request";
  id: string;
  method: Pgx2RpcMethod;
  params?: Record<string, unknown>;
}

export interface Pgx2RpcResponse {
  type: "pgx2-response";
  id: string;
  ok: boolean;
  result?: unknown;
  error?: { code: string; message: string };
}

export interface Pgx2EmbedEvent {
  type: "pgx2-event";
  event:
    | "ready"
    | "document-changed"
    | "shell_shortcut"
    | "shell_command"
    | "shell_fonts"
    | "caret-changed";
  payload?: Record<string, unknown>;
}

export type Pgx2RpcMethod =
  | "ready"
  | "loadFile"
  | "createBlankDocument"
  | "exportPages"
  | "exportPdf"
  | "exportDocx"
  | "exportHtml"
  | "exportEpub"
  | "exportMarkdown"
  | "exportPng"
  | "inspectFile"
  | "openEncryptedFile"
  | "verifyBytes"
  | "getDocumentState"
  | "notifySaved"
  | "getPrintPages"
  | "chrome.set"
  | "automation.execute"
  | "setShellContext"
  | "setDragOver"
  | "getCaretRect"
  | "readParagraphRange"
  | "applyCopilotEdits"
  | "findText"
  | "hitTest"
  | "getSelectionRects"
  | "formatSelection"
  | "enableHostFonts"
  | "hostFontsReply"
  | "shell_shortcut"
  | "shell_command";

export interface DocumentState {
  dirty: boolean;
  revision: number;
  pageCount: number;
  charCount: number;
  caretUtf16?: number;
  canUndo: boolean;
  canRedo: boolean;
  fileName: string;
}

export interface CaretRect {
  x: number;
  y: number;
  width: number;
  height: number;
  pageIndex: number;
  utf16Offset: number;
}

export interface ParagraphRangeItem {
  index: number;
  startUtf16: number;
  endUtf16: number;
  text: string;
}

export interface ParagraphRangeResult {
  totalParagraphs: number;
  start: number;
  paragraphs: ParagraphRangeItem[];
}

export interface CopilotEditResult {
  applied: number;
  revision: number;
  dirty: boolean;
}

export interface PrintPageDescriptor {
  pageIndex: number;
  widthPx: number;
  heightPx: number;
  dpi: number;
  rgba: ArrayBuffer;
}

export interface Pgx2EmbedRuntime {
  openBytes(bytes: Uint8Array): { pageCount: number };
  openBytesWithPassword?(bytes: Uint8Array, password: string): { pageCount: number };
  createBlank(): void;
  exportPages(): Uint8Array;
  exportPdf(): Uint8Array;
  exportDocx(): Uint8Array;
  exportHtml(): Uint8Array;
  exportEpub?(): Uint8Array;
  exportMarkdown?(): string;
  exportPng?(pageIndex?: number, dpi?: number): Uint8Array;
  verifyBytes(bytes: Uint8Array): boolean;
  inspectBytes?(bytes: Uint8Array): Record<string, unknown>;
  getState(): DocumentState;
  renderPageRgba(pageIndex: number, dpi: number): { width: number; height: number; rgba: Uint8Array };
  replaceUtf16(start: number, end: number, text: string): void;
  undo(): void;
  redo(): void;
  registerFontBytes?(family: string, bytes: Uint8Array, faceIndex?: number): void;
  setCaretUtf16?(offset: number): void;
  getCaretRect(utf16Offset?: number, dpi?: number): CaretRect;
  readParagraphRange(start?: number, count?: number): ParagraphRangeResult;
  applyCopilotEdits(payload: unknown): CopilotEditResult;
  findText?(query: string, caseSensitive?: boolean): Record<string, unknown>;
  hitTest?(pageIndex: number, xPt: number, yPt: number): Record<string, unknown>;
  getSelectionRects?(startUtf16: number, endUtf16: number, dpi?: number): Record<string, unknown>;
  applyCharacterStyle?(spec: Record<string, unknown> | string): void;
  setParagraphStyle?(spec: Record<string, unknown> | string): void;
}

export interface Pgx2EmbedBridgeOptions {
  runtime: Pgx2EmbedRuntime;
  onChromeSet?: (chrome: Record<string, unknown>) => void;
  onShellContext?: (ctx: Record<string, unknown>) => void;
  onDragOver?: (active: boolean) => void;
  onShellCommand?: (command: string, args?: Record<string, unknown>) => unknown;
  onHostFontsChanged?: (loadedFamilies: string[]) => void;
  onDocumentChanged?: (reason: string, state: DocumentState) => void;
}

export class Pgx2EmbedBridge {
  private readonly runtime: Pgx2EmbedRuntime;
  private readonly opts: Pgx2EmbedBridgeOptions;
  private port: MessagePort | null = null;
  private hostFonts: HostFontsBridge | null = null;
  private hostFontsEnabled = false;
  private sessionId = "";
  private savedRevision = 0;
  private revision = 0;
  private fileName = "Untitled.pages";
  private chromeState: Record<string, unknown> = { toolbar: true, sidebar: false, statusbar: true };
  private shellContext: Record<string, unknown> = {};
  private dragOver = false;

  constructor(opts: Pgx2EmbedBridgeOptions) {
    this.runtime = opts.runtime;
    this.opts = opts;
  }

  getHostFontsBridge(): HostFontsBridge | null {
    return this.hostFonts;
  }

  isHostFontsEnabled(): boolean {
    return this.hostFontsEnabled;
  }

  attachPort(port: MessagePort, sessionId: string): void {
    this.port = port;
    this.sessionId = sessionId;
    this.hostFonts = new HostFontsBridge(port);
    port.onmessage = (ev: MessageEvent) => {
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

  async syncHostFonts(requestedFamilies?: string[]): Promise<string[]> {
    if (!this.hostFonts || typeof this.runtime.registerFontBytes !== "function") {
      return [];
    }
    const faces = await this.hostFonts.listFonts();
    const wanted = requestedFamilies && requestedFamilies.length > 0
      ? faces.filter((f) => requestedFamilies.includes(f.family))
      : faces;
    const loaded: string[] = [];
    for (const face of wanted) {
      await this.hostFonts.loadAndRegister(
        this.runtime as { registerFontBytes(family: string, bytes: Uint8Array, faceIndex?: number): void },
        face.family,
        face.faceIndex ?? 0
      );
      loaded.push(face.family);
    }
    if (loaded.length > 0) {
      this.opts.onHostFontsChanged?.(loaded);
    }
    return loaded;
  }

  emitEvent(event: Pgx2EmbedEvent["event"], payload?: Record<string, unknown>, transfer?: Transferable[]): void {
    if (!this.port) return;
    const msg: Pgx2EmbedEvent = { type: "pgx2-event", event, payload };
    if (transfer && transfer.length > 0) {
      this.port.postMessage(msg, transfer);
    } else {
      this.port.postMessage(msg);
    }
  }

  emitDocumentChanged(reason: string, notifyLocal = false): void {
    this.revision += 1;
    const state = this.computeDocumentState();
    this.emitEvent("document-changed", { reason, ...state });
    if (notifyLocal) {
      this.opts.onDocumentChanged?.(reason, state);
    }
  }

  emitShellShortcut(shortcut: string, meta?: Record<string, unknown>): void {
    this.emitEvent("shell_shortcut", { shortcut, ...(meta ?? {}) });
  }

  emitShellCommand(command: string, args?: Record<string, unknown>): void {
    this.emitEvent("shell_command", { command, args: args ?? {} });
  }

  private computeDocumentState(): DocumentState {
    const raw = this.runtime.getState();
    return {
      ...raw,
      revision: this.revision,
      dirty: this.revision !== this.savedRevision,
      fileName: this.fileName,
    };
  }

  async handleMessage(data: unknown): Promise<void> {
    if (!data || typeof data !== "object") return;
    if (this.hostFonts && this.hostFonts.handleHostMessage(data)) {
      return;
    }
    const req = data as Partial<Pgx2RpcRequest>;
    if (req.type !== "pgx2-request" || typeof req.id !== "string" || typeof req.method !== "string") {
      return;
    }

    try {
      const { result, transfer } = await this.dispatch(req.method as Pgx2RpcMethod, req.params ?? {});
      const reply: Pgx2RpcResponse = { type: "pgx2-response", id: req.id, ok: true, result };
      if (this.port) {
        if (transfer.length > 0) {
          this.port.postMessage(reply, transfer);
        } else {
          this.port.postMessage(reply);
        }
      }
    } catch (err) {
      const message = err instanceof Error ? err.message : String(err);
      const code = (err as { code?: string })?.code ?? "PGX2_EMBED_ERROR";
      const reply: Pgx2RpcResponse = {
        type: "pgx2-response",
        id: req.id,
        ok: false,
        error: { code, message },
      };
      this.port?.postMessage(reply);
    }
  }

  private async dispatch(
    method: Pgx2RpcMethod,
    params: Record<string, unknown>
  ): Promise<{ result: unknown; transfer: Transferable[] }> {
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
        let view: Uint8Array;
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
        this.opts.onDocumentChanged?.("loadFile", state);
        return { result: { ...state, pageCount: info.pageCount }, transfer: [] };
      }

      case "createBlankDocument": {
        this.runtime.createBlank();
        this.fileName = typeof params.fileName === "string" ? params.fileName : "Untitled.pages";
        this.revision += 1;
        this.savedRevision = this.revision;
        const state = this.computeDocumentState();
        this.emitEvent("document-changed", { reason: "createBlankDocument", ...state });
        this.opts.onDocumentChanged?.("createBlankDocument", state);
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
        this.opts.onDocumentChanged?.("openEncryptedFile", state);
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
        const pages: PrintPageDescriptor[] = [];
        const transfer: Transferable[] = [];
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
        this.opts.onChromeSet?.(this.chromeState);
        return { result: { chrome: this.chromeState }, transfer: [] };
      }

      case "automation.execute": {
        const action = String(params.action ?? "");
        if (action === "replaceUtf16") {
          this.runtime.replaceUtf16(
            Number(params.start ?? 0),
            Number(params.end ?? 0),
            String(params.text ?? "")
          );
          this.emitDocumentChanged("automation.replaceUtf16", true);
          return { result: { ok: true, state: this.computeDocumentState() }, transfer: [] };
        }
        if (action === "setCaretUtf16" && typeof this.runtime.setCaretUtf16 === "function") {
          this.runtime.setCaretUtf16(Number(params.offset ?? 0));
          const rect = this.runtime.getCaretRect(undefined, Number(params.dpi ?? 96));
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
        this.opts.onShellContext?.(this.shellContext);
        return { result: { context: this.shellContext }, transfer: [] };
      }

      case "setDragOver": {
        this.dragOver = Boolean(params.active);
        this.opts.onDragOver?.(this.dragOver);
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
            Number(params.pageIndex ?? 0),
            Number(params.xPt ?? 0),
            Number(params.yPt ?? 0)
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
            Number(params.startUtf16 ?? 0),
            Number(params.endUtf16 ?? 0),
            Number(params.dpi ?? 96)
          ),
          transfer: [],
        };
      }

      case "formatSelection": {
        if (params.character && typeof this.runtime.applyCharacterStyle === "function") {
          this.runtime.applyCharacterStyle(params.character as Record<string, unknown>);
        }
        if (params.paragraph && typeof this.runtime.setParagraphStyle === "function") {
          this.runtime.setParagraphStyle(params.paragraph as Record<string, unknown>);
        }
        this.emitDocumentChanged("formatSelection", true);
        return { result: { ok: true, state: this.computeDocumentState() }, transfer: [] };
      }

      case "enableHostFonts": {
        this.hostFontsEnabled = params.enabled !== false;
        const families = Array.isArray(params.families)
          ? params.families.map((f) => String(f))
          : undefined;
        let synced: string[] = [];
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
        const shortcut = String(params.shortcut ?? "");
        this.emitShellShortcut(shortcut, params);
        return { result: { handled: true, shortcut }, transfer: [] };
      }

      case "shell_command": {
        const command = String(params.command ?? "");
        const out = this.opts.onShellCommand?.(command, params);
        return { result: { handled: true, command, output: out ?? null }, transfer: [] };
      }

      default:
        throw Object.assign(new Error(`Unsupported RPC method '${String(method)}'`), {
          code: "PGX2_METHOD_NOT_FOUND",
        });
    }
  }
}

export function installWindowEmbedHandshake(
  bridge: Pgx2EmbedBridge,
  options?: { allowOpaqueOrigin?: boolean }
): () => void {
  const allowOpaque = options?.allowOpaqueOrigin === true;
  const listener = (ev: MessageEvent) => {
    if (!allowOpaque && !isUsableParentOrigin(ev.origin)) {
      return;
    }
    const data = ev.data as Partial<Pgx2ConnectMessage> | null;
    if (!data || data.type !== "pgx2-connect" || data.version !== PGX2_EMBED_PROTOCOL_VERSION) {
      return;
    }
    const port = ev.ports?.[0];
    if (!port) return;
    bridge.attachPort(port, String(data.sessionId ?? "default"));
  };
  if (typeof globalThis.addEventListener === "function") {
    globalThis.addEventListener("message", listener as EventListener);
    return () => globalThis.removeEventListener("message", listener as EventListener);
  }
  return () => {};
}
