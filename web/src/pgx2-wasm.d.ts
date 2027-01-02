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
  caretUtf16: number;
  canUndo: boolean;
  canRedo: boolean;
  fileName: string;
}

export interface Pgx2InspectResult {
  valid: boolean;
  encrypted: boolean;
  formatKind: string;
  passwordHint: string | null;
  iterations: number;
  encryptedEntryCount: number;
}

export interface Pgx2PageLayoutInfo {
  pageIndex: number;
  pageNumber: number;
  widthPt: number;
  heightPt: number;
  leftMarginPt: number;
  rightMarginPt: number;
  topMarginPt: number;
  bottomMarginPt: number;
  headerY: number;
  footerY: number;
  parity: "recto" | "verso";
  backgroundHex: string | null;
}

export interface Pgx2SpreadSlot {
  kind: "solo_right" | "solo_left" | "pair";
  leftPage: number | null;
  rightPage: number | null;
}

export interface Pgx2PagesLayout {
  pageCount: number;
  documentMode: "word_processing" | "page_layout_canvas";
  facingPages: boolean;
  spreadSlots: Pgx2SpreadSlot[];
  pages: Pgx2PageLayoutInfo[];
}

export interface Pgx2HitTestResult {
  kind: "body" | "floatingShape" | "linkedFrame" | "tocEntry" | "drawable" | "none";
  pageIndex: number;
  utf16Offset: number;
  shapeId?: number;
  threadId?: number;
  frameId?: number;
  tocId?: number;
  entryIndex?: number;
  targetPageIndex?: number;
  drawableId?: number;
}

export interface Pgx2SelectionRect {
  pageIndex: number;
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface Pgx2SelectionRectsResult {
  startUtf16: number;
  endUtf16: number;
  rects: Pgx2SelectionRect[];
}

export interface Pgx2FindMatch {
  startUtf16: number;
  endUtf16: number;
  pageIndex: number;
  xPt: number;
  yPt: number;
  widthPt: number;
  heightPt: number;
  preview: string;
}

export interface Pgx2FindResult {
  query: string;
  caseSensitive: boolean;
  total: number;
  matches: Pgx2FindMatch[];
}

export interface Pgx2SelectionStyle {
  fontFamily: string;
  fontSizePt: number;
  bold: boolean;
  italic: boolean;
  underline: boolean;
  strikethru: boolean;
  colorHex: string;
  backgroundHex: string | null;
  alignment: "left" | "center" | "right" | "justified";
  spaceBeforePt: number;
  spaceAfterPt: number;
  lineSpacing: number;
  leftIndentPt: number;
  firstLineIndentPt: number;
  paragraphStyleName: string;
}

export interface Pgx2DocumentMetadata {
  engineVersion: string;
  documentMode: "word_processing" | "page_layout_canvas";
  facingPages: boolean;
  pageSetup: {
    pageWidthPt: number;
    pageHeightPt: number;
    leftMarginPt: number;
    rightMarginPt: number;
    topMarginPt: number;
    bottomMarginPt: number;
    headerMarginPt: number;
    footerMarginPt: number;
    paperId: string;
    headerText: string;
    footerText: string;
  };
  counts: {
    pages: number;
    paragraphs: number;
    words: number;
    charsUtf16: number;
    tables: number;
    charts: number;
    equations: number;
    footnotes: number;
    comments: number;
    trackedChanges: number;
    drawables: number;
    tocEntries: number;
  };
  registeredFonts: string[];
  paragraphStyles: Array<{
    id: number;
    name: string;
    fontSizePt: number;
    bold: boolean;
    headingLevel: number | null;
  }>;
  tables: Array<{
    index: number;
    name: string;
    rows: number;
    cols: number;
    headerRows: number;
    cells: Array<{ row: number; col: number; value: string }>;
  }>;
  tocEntries: Array<{
    title: string;
    level: number;
    targetPageIndex: number;
    pageLabel: string;
  }>;
  footnotes: Array<{ number: number; anchorUtf16: number; text: string }>;
  comments: Array<{ startUtf16: number; endUtf16: number; author: string; text: string }>;
  trackedChanges: Array<{ kind: string; startUtf16: number; endUtf16: number; text: string }>;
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
  inspectBytes(bytes: Uint8Array): Pgx2InspectResult;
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
  openBytesWithPassword(bytes: Uint8Array, password: string): { pageCount: number };
  openTemplateBytes(bytes: Uint8Array): { pageCount: number };
  createBlank(): void;
  createSample(): { pageCount: number };
  pageCount(): number;
  getPagesLayout(): Pgx2PagesLayout;
  renderPageRgbaZeroCopy(pageIndex?: number, dpi?: number): Pgx2ZeroCopyFrame;
  renderPageRgba(pageIndex?: number, dpi?: number): { width: number; height: number; rgba: Uint8Array };
  renderPageRgbaExactDpiZeroCopy(pageIndex?: number, dpi?: number): Pgx2ZeroCopyFrame;
  renderPageRgbaExactDpi(pageIndex?: number, dpi?: number): { width: number; height: number; rgba: Uint8Array };
  renderPgxw(pageIndex?: number, dpi?: number): Uint8Array;
  hitTest(pageIndex: number, xPt: number, yPt: number): Pgx2HitTestResult;
  getSelectionRects(startUtf16: number, endUtf16: number, dpi?: number): Pgx2SelectionRectsResult;
  readUtf16Range(start: number, end: number): string;
  replaceUtf16(start: number, end: number, text: string): void;
  typeCoalescedUtf16(offset: number, text: string): void;
  setImeComposition(active: boolean, start: number, end: number, text: string): number;
  findText(query: string, caseSensitive?: boolean): Pgx2FindResult;
  setCaretUtf16(offset?: number): void;
  getCaretRect(utf16Offset?: number, dpi?: number): Pgx2CaretRect;
  readParagraphRange(start?: number, count?: number): Pgx2ParagraphRange;
  applyCopilotEdits(payload: unknown): Pgx2CopilotEditResult;
  getDocumentMetadata(): Pgx2DocumentMetadata;
  getSelectionStyle(startUtf16?: number, endUtf16?: number): Pgx2SelectionStyle;
  applyCharacterStyle(spec: Record<string, unknown> | string): void;
  setParagraphStyle(spec: Record<string, unknown> | string): void;
  setPageSetup(spec: Record<string, unknown> | string): void;
  mutateTableCell(spec: Record<string, unknown> | string): void;
  insertFootnote(offset: number, text: string): number;
  deleteFootnote(offset: number): void;
  insertHyperlink(start: number, end: number, url: string): number;
  insertToc(title?: string, scope?: number): number;
  resolveTrackedChanges(accept?: boolean): number;
  undo(): void;
  redo(): void;
  exportPdf(): Uint8Array;
  exportPages(): Uint8Array;
  saveEncryptedPages(password: string, passwordHint?: string): Uint8Array;
  exportDocx(): Uint8Array;
  exportHtml(): Uint8Array;
  exportEpub(): Uint8Array;
  exportMarkdown(): string;
  exportPng(pageIndex?: number, dpi?: number): Uint8Array;
  importDocx(bytes: Uint8Array): { pageCount: number };
  importHtml(html: string): { pageCount: number };
  importEpub(bytes: Uint8Array): { pageCount: number };
  verifyBytes(bytes: Uint8Array): boolean;
  inspectBytes(bytes: Uint8Array): Pgx2InspectResult;
  getState(): Pgx2SessionState;
  free(): void;
}
