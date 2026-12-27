import type { HostFontsBridge } from "./host-fonts.d.ts";

export declare const PGX2_EMBED_PROTOCOL_VERSION: 1;
export declare const PGX2_MAX_FILE_BYTES: number;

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

export declare const PGX2_DEFAULT_CAPABILITIES: readonly Pgx2EmbedCapability[];

export declare function isUsableParentOrigin(origin: string): boolean;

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

export interface ParagraphRangeResult {
  totalParagraphs: number;
  start: number;
  paragraphs: Array<{ index: number; startUtf16: number; endUtf16: number; text: string }>;
}

export interface CopilotEditResult {
  applied: number;
  revision: number;
  dirty: boolean;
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

export declare class Pgx2EmbedBridge {
  constructor(opts: Pgx2EmbedBridgeOptions);
  getHostFontsBridge(): HostFontsBridge | null;
  isHostFontsEnabled(): boolean;
  attachPort(port: MessagePort, sessionId: string): void;
  syncHostFonts(requestedFamilies?: string[]): Promise<string[]>;
  emitEvent(event: Pgx2EmbedEvent["event"], payload?: Record<string, unknown>, transfer?: Transferable[]): void;
  emitDocumentChanged(reason: string, notifyLocal?: boolean): void;
  emitShellShortcut(shortcut: string, meta?: Record<string, unknown>): void;
  emitShellCommand(command: string, args?: Record<string, unknown>): void;
  handleMessage(data: unknown): Promise<void>;
}

export declare function installWindowEmbedHandshake(
  bridge: Pgx2EmbedBridge,
  options?: { allowOpaqueOrigin?: boolean }
): () => void;
