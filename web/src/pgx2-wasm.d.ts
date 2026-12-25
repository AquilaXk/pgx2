export declare const PGX2_MAX_DOCUMENT_BYTES: number;

export interface Pgx2ZeroCopyFrame {
  width: number;
  height: number;
  ptr: number;
  byteLength: number;
  rgba: Uint8ClampedArray;
}

export interface Pgx2SessionState {
  dirty: boolean;
  revision: number;
  pageCount: number;
  charCount: number;
  canUndo: boolean;
  canRedo: boolean;
  fileName: string;
}

export declare function loadPgx2Wasm(
  source?: Uint8Array | ArrayBuffer | URL | string
): Promise<Pgx2WasmModule>;

export declare class Pgx2WasmModule {
  readonly exports: Record<string, unknown>;
  readonly memory: WebAssembly.Memory;
  seedHostEntropy(seedBytes?: Uint8Array): void;
  syncHostClock(): void;
  verifyBytes(bytes: Uint8Array): boolean;
  createSession(): Pgx2Session;
  createSample(): Pgx2Session;
}

export interface Pgx2CaretRect {
  x: number;
  y: number;
  width: number;
  height: number;
  pageIndex: number;
  utf16Offset: number;
}

export interface Pgx2ParagraphRange {
  totalParagraphs: number;
  start: number;
  paragraphs: Array<{ index: number; startUtf16: number; endUtf16: number; text: string }>;
}

export interface Pgx2CopilotEditResult {
  applied: number;
  revision: number;
  dirty: boolean;
}

export declare class Pgx2Session {
  readonly handle: number;
  closed: boolean;
  lastError(): string;
  registerFontBytes(family: string, bytes: Uint8Array, faceIndex?: number): void;
  openBytes(bytes: Uint8Array): { pageCount: number };
  createBlank(): void;
  createSample(): { pageCount: number };
  pageCount(): number;
  renderPageRgbaZeroCopy(pageIndex?: number, dpi?: number): Pgx2ZeroCopyFrame;
  renderPageRgba(pageIndex?: number, dpi?: number): { width: number; height: number; rgba: Uint8Array };
  renderPgxw(pageIndex?: number, dpi?: number): Uint8Array;
  replaceUtf16(start: number, end: number, text: string): void;
  setCaretUtf16(offset?: number): void;
  getCaretRect(utf16Offset?: number, dpi?: number): Pgx2CaretRect;
  readParagraphRange(start?: number, count?: number): Pgx2ParagraphRange;
  applyCopilotEdits(payload: unknown): Pgx2CopilotEditResult;
  undo(): void;
  redo(): void;
  exportPdf(): Uint8Array;
  exportPages(): Uint8Array;
  exportDocx(): Uint8Array;
  exportHtml(): Uint8Array;
  verifyBytes(bytes: Uint8Array): boolean;
  getState(): Pgx2SessionState;
  free(): void;
}
