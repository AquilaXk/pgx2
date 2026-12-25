export declare const PGX2_EMBED_PROTOCOL_VERSION: 1;
export declare const PGX2_MAX_FILE_BYTES: number;

export type Pgx2EmbedCapability =
  | "transferable-array-buffer"
  | "host-fonts-v1"
  | "document-change-events-v1"
  | "zero-copy-rgba8"
  | "pgxw-canvas2d"
  | "export-pages"
  | "export-pdf"
  | "export-docx"
  | "export-html";

export declare const PGX2_DEFAULT_CAPABILITIES: readonly Pgx2EmbedCapability[];

export type Pgx2RpcMethod =
  | "ready"
  | "loadFile"
  | "createBlankDocument"
  | "exportPages"
  | "exportPdf"
  | "exportDocx"
  | "exportHtml"
  | "verifyBytes"
  | "getDocumentState"
  | "notifySaved"
  | "getPrintPages"
  | "chrome.set"
  | "automation.execute"
  | "setShellContext"
  | "setDragOver"
  | "getCaretRect"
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
  canUndo: boolean;
  canRedo: boolean;
  fileName: string;
}

export interface Pgx2EmbedRuntime {
  openBytes(bytes: Uint8Array): { pageCount: number };
  createBlank(): void;
  exportPages(): Uint8Array;
  exportPdf(): Uint8Array;
  exportDocx(): Uint8Array;
  exportHtml(): Uint8Array;
  verifyBytes(bytes: Uint8Array): boolean;
  getState(): DocumentState;
  renderPageRgba(pageIndex: number, dpi: number): { width: number; height: number; rgba: Uint8Array };
  replaceUtf16(start: number, end: number, text: string): void;
  undo(): void;
  redo(): void;
  registerFontBytes?(family: string, bytes: Uint8Array, faceIndex?: number): void;
}

export interface Pgx2EmbedBridgeOptions {
  runtime: Pgx2EmbedRuntime;
  onChromeSet?: (chrome: Record<string, unknown>) => void;
  onShellContext?: (ctx: Record<string, unknown>) => void;
  onDragOver?: (active: boolean) => void;
  onShellCommand?: (command: string, args?: Record<string, unknown>) => unknown;
}

export declare class Pgx2EmbedBridge {
  constructor(opts: Pgx2EmbedBridgeOptions);
  attachPort(port: MessagePort, sessionId: string): void;
  emitEvent(event: Pgx2EmbedEvent["event"], payload?: Record<string, unknown>, transfer?: Transferable[]): void;
  emitDocumentChanged(reason: string): void;
  emitShellShortcut(shortcut: string, meta?: Record<string, unknown>): void;
  emitShellCommand(command: string, args?: Record<string, unknown>): void;
  handleMessage(data: unknown): Promise<void>;
}

export declare function installWindowEmbedHandshake(bridge: Pgx2EmbedBridge): () => void;
