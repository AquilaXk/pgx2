import {
  PGX2_RENDER_MODE,
  loadPgx2Wasm,
  computeExactRenderDpi,
  getSrgbCanvas2DContext,
  isPixelAccurateRenderMode,
  blitRgbaToCanvas2D,
  renderPgxwToCanvas2D,
  swapCanvasElement,
  WebGpuPageRenderer,
  Pgx2EmbedBridge,
  HostFontsBridge,
  installWindowEmbedHandshake,
} from "./src/index.js";

const BUNDLED_FONTS = [
  {
    url: "/assets/fonts/Carlito-Regular.ttf",
    aliases: ["Carlito", "Calibri"],
  },
  {
    url: "/assets/fonts/Carlito-Bold.ttf",
    aliases: ["Carlito-Bold", "Calibri-Bold"],
  },
  {
    url: "/assets/fonts/Carlito-Italic.ttf",
    aliases: ["Carlito-Italic", "Calibri-Italic"],
  },
  {
    url: "/assets/fonts/Carlito-BoldItalic.ttf",
    aliases: ["Carlito-BoldItalic", "Calibri-BoldItalic"],
  },
  {
    url: "/assets/fonts/LiberationSans-Regular.ttf",
    aliases: [
      "Liberation Sans",
      "Helvetica Neue",
      "HelveticaNeue",
      "Helvetica",
      "Arial",
      "ArialMT",
      "SansSerif",
    ],
  },
  {
    url: "/assets/fonts/LiberationSans-Bold.ttf",
    aliases: ["LiberationSans-Bold", "HelveticaNeue-Bold", "Helvetica-Bold", "Arial-BoldMT"],
  },
  {
    url: "/assets/fonts/LiberationSans-Italic.ttf",
    aliases: ["LiberationSans-Italic", "HelveticaNeue-Italic", "Helvetica-Oblique", "Arial-ItalicMT"],
  },
  {
    url: "/assets/fonts/LiberationSans-BoldItalic.ttf",
    aliases: [
      "LiberationSans-BoldItalic",
      "HelveticaNeue-BoldItalic",
      "Helvetica-BoldOblique",
      "Arial-BoldItalicMT",
    ],
  },
  {
    url: "/assets/fonts/DejaVuSans.ttf",
    aliases: ["DejaVu Sans", "LucidaGrande"],
  },
  {
    url: "/assets/fonts/DejaVuSans-Bold.ttf",
    aliases: ["DejaVuSans-Bold", "LucidaGrande-Bold"],
  },
  {
    url: "/assets/fonts/LiberationMono-Regular.ttf",
    aliases: ["Liberation Mono", "Courier", "CourierNewPSMT", "Menlo-Regular"],
  },
  {
    url: "/assets/fonts/LiberationMono-Bold.ttf",
    aliases: ["LiberationMono-Bold", "Courier-Bold", "CourierNewPS-BoldMT", "Menlo-Bold"],
  },
  {
    url: "/assets/fonts/LiberationSerif-Regular.ttf",
    aliases: ["Liberation Serif", "Times-Roman", "TimesNewRomanPSMT", "Georgia"],
  },
  {
    url: "/assets/fonts/LiberationSerif-Bold.ttf",
    aliases: ["LiberationSerif-Bold", "Times-Bold", "TimesNewRomanPS-BoldMT", "Georgia-Bold"],
  },
  {
    url: "/assets/fonts/NotoSansKR-Subset-Regular.ttf",
    aliases: [
      "Noto Sans KR",
      "AppleSDGothicNeo",
      "AppleSDGothicNeo-Regular",
      "AppleSDGothicNeo-Medium",
      "AppleSDGothicNeo-Light",
      "NanumGothic",
      "MalgunGothic",
    ],
  },
  {
    url: "/assets/fonts/NotoSansKR-Subset-Bold.ttf",
    aliases: [
      "NotoSansKR-Bold",
      "AppleSDGothicNeo-Bold",
      "AppleSDGothicNeo-SemiBold",
      "NanumGothicBold",
      "MalgunGothicBold",
    ],
  },
];

const toolbar = document.getElementById("toolbar");
const sidebarLeft = document.getElementById("sidebar-left");
const inspectorRight = document.getElementById("inspector-right");
const statusbar = document.getElementById("statusbar");
const statusEl = document.getElementById("status");
const statusPageEl = document.getElementById("status-page");
const statusWordsEl = document.getElementById("status-words");
const statusCaretEl = document.getElementById("status-caret");
const docTitleEl = document.getElementById("doc-title");
const dirtyDotEl = document.getElementById("dirty-dot");
const errorBanner = document.getElementById("error-banner");
const errorBannerText = document.getElementById("error-banner-text");
const dropOverlay = document.getElementById("drop-overlay");
const findBar = document.getElementById("find-bar");
const findInput = /** @type {HTMLInputElement} */ (document.getElementById("find-input"));
const findCase = /** @type {HTMLInputElement} */ (document.getElementById("find-case"));
const findCountEl = document.getElementById("find-count");
const replaceInput = /** @type {HTMLInputElement} */ (document.getElementById("replace-input"));
const thumbList = document.getElementById("thumbnail-list");
const thumbCountEl = document.getElementById("thumb-count");
const canvasStage = document.getElementById("canvas-stage");
const pagesContainer = document.getElementById("pages-container");
const imeProxy = /** @type {HTMLTextAreaElement} */ (document.getElementById("ime-proxy"));
const rulerTopWrap = document.getElementById("ruler-top-wrap");
const rulerTop = /** @type {HTMLCanvasElement} */ (document.getElementById("ruler-top"));
const rulerLeft = /** @type {HTMLCanvasElement} */ (document.getElementById("ruler-left"));

const fileInput = /** @type {HTMLInputElement} */ (document.getElementById("file-input"));
const exportSelect = /** @type {HTMLSelectElement} */ (document.getElementById("export-select"));
const zoomSelect = /** @type {HTMLSelectElement} */ (document.getElementById("zoom-select"));
const modeSelect = /** @type {HTMLSelectElement} */ (document.getElementById("render-mode"));
const btnUndo = /** @type {HTMLButtonElement} */ (document.getElementById("btn-undo"));
const btnRedo = /** @type {HTMLButtonElement} */ (document.getElementById("btn-redo"));
const btnSpread = document.getElementById("btn-spread");
const btnRulers = document.getElementById("btn-rulers");

const modalPwOpen = document.getElementById("modal-password-open");
const pwOpenHint = document.getElementById("pw-open-hint");
const pwOpenInput = /** @type {HTMLInputElement} */ (document.getElementById("pw-open-input"));
const pwOpenError = document.getElementById("pw-open-error");
const modalPwSave = document.getElementById("modal-password-save");
const pwSaveInput = /** @type {HTMLInputElement} */ (document.getElementById("pw-save-input"));
const pwSaveHint = /** @type {HTMLInputElement} */ (document.getElementById("pw-save-hint"));
const pwSaveError = document.getElementById("pw-save-error");

let wasmMod = null;
let session = null;
let embedBridge = null;

let currentFileName = "Untitled.pages";
let currentPage = 0;
let zoomMode = "1";
let zoomScale = 1.0;
let spreadEnabled = false;
let rulersEnabled = false;
let renderMode = "rgba8";
let activeTab = "format";

let caretUtf16 = 0;
let selectionAnchor = 0;
let selectionFocus = 0;
let pointerSelecting = false;
let imeComposing = false;
let imeStart = 0;

let pagesLayout = null;
let lastMetadata = null;
let findMatches = [];
let activeFindIndex = -1;
let pendingEncryptedFile = null;

/** @type {Map<number, { frame: HTMLElement, canvas: HTMLCanvasElement, selectionLayer: HTMLElement, caretEl: HTMLElement, guideEl: HTMLElement, backend: string, gpu: WebGpuPageRenderer | null }>} */
const pageViews = new Map();

function setStatus(text) {
  if (statusEl) statusEl.textContent = text;
}

function showError(err) {
  const msg = err instanceof Error ? err.message : String(err);
  if (errorBanner && errorBannerText) {
    errorBannerText.textContent = msg;
    errorBanner.hidden = false;
  }
  setStatus(`Error: ${msg}`);
}

function clearError() {
  if (errorBanner) errorBanner.hidden = true;
}

function runAction(fn) {
  try {
    clearError();
    return fn();
  } catch (err) {
    showError(err);
    return undefined;
  }
}

async function runAsyncAction(fn) {
  try {
    clearError();
    return await fn();
  } catch (err) {
    showError(err);
    return undefined;
  }
}

function getSelectionRange() {
  const lo = Math.min(selectionAnchor, selectionFocus);
  const hi = Math.max(selectionAnchor, selectionFocus);
  return { start: lo, end: hi, collapsed: lo === hi };
}

function setCaretAndSelection(offset, extend = false) {
  const state = session ? session.getState() : { charCount: 0 };
  const clamped = Math.max(0, Math.min(state.charCount, Math.floor(offset)));
  caretUtf16 = clamped;
  selectionFocus = clamped;
  if (!extend) selectionAnchor = clamped;
  session?.setCaretUtf16(clamped);
  updateOverlays();
  syncFormatInspector();
  updateStatusBar();
}

function downloadBlob(bytes, mime, filename) {
  const url = URL.createObjectURL(new Blob([bytes], { type: mime }));
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  a.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

function baseFileNameWithoutExt() {
  return currentFileName.replace(/\.[^.]+$/, "") || "document";
}

function computeZoomScale() {
  if (!pagesLayout || !pagesLayout.pages.length || !canvasStage) return 1.0;
  const page = pagesLayout.pages[Math.min(currentPage, pagesLayout.pages.length - 1)];
  const baseW = page.widthPt * (96 / 72);
  const baseH = page.heightPt * (96 / 72);
  const availW = Math.max(240, canvasStage.clientWidth - 80);
  const availH = Math.max(240, canvasStage.clientHeight - 64);
  if (zoomMode === "fit-width") {
    const divisor = spreadEnabled ? 2.05 : 1.0;
    return Math.max(0.25, Math.min(4.0, availW / (baseW * divisor)));
  }
  if (zoomMode === "fit-page") {
    const divisor = spreadEnabled ? 2.05 : 1.0;
    return Math.max(0.25, Math.min(4.0, Math.min(availW / (baseW * divisor), availH / baseH)));
  }
  const parsed = Number(zoomMode);
  return Number.isFinite(parsed) ? Math.max(0.25, Math.min(4.0, parsed)) : 1.0;
}

async function loadBundledFonts() {
  if (!session) return 0;
  let loaded = 0;
  for (const font of BUNDLED_FONTS) {
    try {
      const resp = await fetch(font.url);
      if (!resp.ok) continue;
      const bytes = new Uint8Array(await resp.arrayBuffer());
      for (const alias of font.aliases) {
        session.registerFontBytes(alias, bytes, 0);
      }
      loaded += 1;
    } catch {
      // Optional when embedded without bundled dev-server font route.
    }
  }
  return loaded;
}

function disposePageViews() {
  for (const view of pageViews.values()) {
    view.gpu?.dispose();
  }
  pageViews.clear();
}

function createPageView(pageInfo) {
  const frame = document.createElement("div");
  frame.className = "page-frame";
  frame.dataset.pageIndex = String(pageInfo.pageIndex);

  const canvas = document.createElement("canvas");
  canvas.className = "page-canvas";
  frame.appendChild(canvas);

  const guideEl = document.createElement("div");
  guideEl.className = "margin-guide-overlay";
  guideEl.hidden = !rulersEnabled;
  frame.appendChild(guideEl);

  const selectionLayer = document.createElement("div");
  selectionLayer.className = "selection-layer";
  frame.appendChild(selectionLayer);

  const caretEl = document.createElement("div");
  caretEl.className = "caret-el";
  caretEl.hidden = true;
  frame.appendChild(caretEl);

  const view = {
    frame,
    canvas,
    selectionLayer,
    caretEl,
    guideEl,
    backend: "2d",
    gpu: null,
  };

  attachPagePointerHandlers(frame, pageInfo.pageIndex);
  pageViews.set(pageInfo.pageIndex, view);
  return view;
}

function pageCoordsFromPointer(ev, pageIndex) {
  const view = pageViews.get(pageIndex);
  const info = pagesLayout?.pages[pageIndex];
  if (!view || !info) return null;
  const rect = view.frame.getBoundingClientRect();
  const xPt = ((ev.clientX - rect.left) / Math.max(1, rect.width)) * info.widthPt;
  const yPt = ((ev.clientY - rect.top) / Math.max(1, rect.height)) * info.heightPt;
  return { xPt: Math.max(0, Math.min(info.widthPt, xPt)), yPt: Math.max(0, Math.min(info.heightPt, yPt)) };
}

function selectWordAt(offset) {
  if (!session) return;
  const state = session.getState();
  const winStart = Math.max(0, offset - 64);
  const winEnd = Math.min(state.charCount, offset + 64);
  const chunk = session.readUtf16Range(winStart, winEnd);
  const local = offset - winStart;
  const isWord = (ch) => /[\p{L}\p{N}_]/u.test(ch);
  let s = local;
  let e = local;
  while (s > 0 && isWord(chunk[s - 1])) s -= 1;
  while (e < chunk.length && isWord(chunk[e])) e += 1;
  selectionAnchor = winStart + s;
  selectionFocus = winStart + e;
  caretUtf16 = selectionFocus;
  session.setCaretUtf16(caretUtf16);
  updateOverlays();
  syncFormatInspector();
  updateStatusBar();
}

function selectParagraphAt(offset) {
  if (!session) return;
  const state = session.getState();
  const full = session.readUtf16Range(0, state.charCount);
  let s = offset;
  let e = offset;
  while (s > 0 && full[s - 1] !== "\n") s -= 1;
  while (e < full.length && full[e] !== "\n") e += 1;
  selectionAnchor = s;
  selectionFocus = e;
  caretUtf16 = e;
  session.setCaretUtf16(caretUtf16);
  updateOverlays();
  syncFormatInspector();
  updateStatusBar();
}

function attachPagePointerHandlers(frame, pageIndex) {
  frame.addEventListener("pointerdown", (ev) => {
    if (!session || ev.button !== 0) return;
    ev.preventDefault();
    currentPage = pageIndex;
    const coords = pageCoordsFromPointer(ev, pageIndex);
    if (!coords) return;
    const hit = runAction(() => session.hitTest(pageIndex, coords.xPt, coords.yPt));
    if (!hit) return;
    if (hit.kind === "tocEntry" && typeof hit.targetPageIndex === "number") {
      scrollToPage(hit.targetPageIndex);
      return;
    }
    if (ev.detail === 2) {
      selectWordAt(hit.utf16Offset);
    } else if (ev.detail >= 3) {
      selectParagraphAt(hit.utf16Offset);
    } else {
      pointerSelecting = true;
      setCaretAndSelection(hit.utf16Offset, ev.shiftKey);
    }
    focusImeProxy();
    updateActivePageHighlight();
  });

  frame.addEventListener("pointermove", (ev) => {
    if (!pointerSelecting || !session) return;
    const coords = pageCoordsFromPointer(ev, pageIndex);
    if (!coords) return;
    const hit = session.hitTest(pageIndex, coords.xPt, coords.yPt);
    setCaretAndSelection(hit.utf16Offset, true);
  });
}

window.addEventListener("pointerup", () => {
  pointerSelecting = false;
});

function focusImeProxy() {
  if (!imeProxy) return;
  imeProxy.focus({ preventScroll: true });
}

function buildViewportDom() {
  if (!pagesContainer || !pagesLayout) return;
  disposePageViews();
  pagesContainer.innerHTML = "";

  if (spreadEnabled && pagesLayout.spreadSlots?.length) {
    for (const slot of pagesLayout.spreadSlots) {
      const row = document.createElement("div");
      row.className = "spread-row";
      if (slot.leftPage !== null && pagesLayout.pages[slot.leftPage]) {
        row.appendChild(createPageView(pagesLayout.pages[slot.leftPage]).frame);
      }
      if (slot.rightPage !== null && pagesLayout.pages[slot.rightPage]) {
        row.appendChild(createPageView(pagesLayout.pages[slot.rightPage]).frame);
      }
      pagesContainer.appendChild(row);
    }
  } else {
    for (const pageInfo of pagesLayout.pages) {
      pagesContainer.appendChild(createPageView(pageInfo).frame);
    }
  }
}

async function renderSinglePageView(pageIndex) {
  if (!session || !pagesLayout) return "";
  const view = pageViews.get(pageIndex);
  const info = pagesLayout.pages[pageIndex];
  if (!view || !info) return "";

  const cssW = Math.max(1, Math.round(info.widthPt * (96 / 72) * zoomScale));
  const cssH = Math.max(1, Math.round(info.heightPt * (96 / 72) * zoomScale));
  view.frame.style.width = `${cssW}px`;
  view.frame.style.height = `${cssH}px`;

  if (rulersEnabled) {
    view.guideEl.hidden = false;
    view.guideEl.style.left = `${(info.leftMarginPt / info.widthPt) * 100}%`;
    view.guideEl.style.right = `${(info.rightMarginPt / info.widthPt) * 100}%`;
    view.guideEl.style.top = `${(info.topMarginPt / info.heightPt) * 100}%`;
    view.guideEl.style.bottom = `${(info.bottomMarginPt / info.heightPt) * 100}%`;
  } else {
    view.guideEl.hidden = true;
  }

  const dpr = Math.max(1, Math.min(3, window.devicePixelRatio || 1));
  const baseDpi = 96 * zoomScale;
  const rawExactDpi = Math.max(36, Math.min(600, baseDpi * dpr));
  const exactDpi = computeExactRenderDpi(baseDpi, dpr, info);
  const wantsWebGpu = renderMode === PGX2_RENDER_MODE.WEBGPU;

  if (wantsWebGpu && view.backend !== "webgpu") {
    view.gpu?.dispose();
    view.canvas = swapCanvasElement(view.canvas);
    view.gpu = new WebGpuPageRenderer(view.canvas);
    const chosen = await view.gpu.init();
    view.backend = chosen;
  } else if (!wantsWebGpu && view.backend === "webgpu") {
    view.gpu?.dispose();
    view.gpu = null;
    view.canvas = swapCanvasElement(view.canvas);
    view.backend = "2d";
  }

  if (renderMode === PGX2_RENDER_MODE.PGXW_PREVIEW && !isPixelAccurateRenderMode(renderMode)) {
    const pgxwDpi = Math.max(36, Math.min(300, Math.round(exactDpi)));
    view.canvas.style.width = `${cssW}px`;
    view.canvas.style.height = `${cssH}px`;
    const pgxw = session.renderPgxw(pageIndex, pgxwDpi);
    renderPgxwToCanvas2D(view.canvas, pgxw);
    return `PGXW Preview ${pgxwDpi}dpi`;
  }
  const frame = session.renderPageRgbaExactDpiZeroCopy(pageIndex, exactDpi);
  const exactCssW = exactDpi === rawExactDpi ? frame.width / dpr : cssW;
  const exactCssH = exactDpi === rawExactDpi ? frame.height / dpr : cssH;
  view.frame.style.width = `${exactCssW}px`;
  view.frame.style.height = `${exactCssH}px`;
  view.canvas.style.width = `${exactCssW}px`;
  view.canvas.style.height = `${exactCssH}px`;
  const dpiLabel = Number.isInteger(exactDpi) ? `${exactDpi}` : exactDpi.toFixed(2);
  if (wantsWebGpu && view.gpu) {
    const used = view.gpu.present(frame);
    return `${used.toUpperCase()} ${frame.width}×${frame.height} @${dpiLabel}dpi`;
  }
  blitRgbaToCanvas2D(view.canvas, frame);
  return `RGBA8 ${frame.width}×${frame.height} @${dpiLabel}dpi`;
}

function renderThumbnails() {
  if (!session || !thumbList || !pagesLayout) return;
  thumbList.innerHTML = "";
  if (thumbCountEl) thumbCountEl.textContent = String(pagesLayout.pageCount);
  const dpr = Math.max(1, Math.min(3, window.devicePixelRatio || 1));
  for (const pageInfo of pagesLayout.pages) {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = `thumb-item${pageInfo.pageIndex === currentPage ? " active" : ""}`;
    btn.dataset.pageIndex = String(pageInfo.pageIndex);

    const tc = document.createElement("canvas");
    tc.className = "thumb-canvas";
    const thumbDpi = computeExactRenderDpi(42, dpr, pageInfo);
    const frame = session.renderPageRgbaExactDpiZeroCopy(pageInfo.pageIndex, thumbDpi);
    blitRgbaToCanvas2D(tc, frame);

    const lbl = document.createElement("span");
    lbl.className = "thumb-label";
    lbl.textContent = String(pageInfo.pageNumber);

    btn.appendChild(tc);
    btn.appendChild(lbl);
    btn.addEventListener("click", () => scrollToPage(pageInfo.pageIndex));
    thumbList.appendChild(btn);
  }
}

function updateActivePageHighlight() {
  for (const [idx, view] of pageViews.entries()) {
    view.frame.classList.toggle("active-page", idx === currentPage);
  }
  if (thumbList) {
    for (const el of thumbList.querySelectorAll(".thumb-item")) {
      el.classList.toggle("active", Number(el.dataset.pageIndex) === currentPage);
    }
  }
  updateStatusBar();
}

function scrollToPage(pageIndex) {
  if (!pagesLayout) return;
  currentPage = Math.max(0, Math.min(pagesLayout.pageCount - 1, pageIndex));
  const view = pageViews.get(currentPage);
  view?.frame.scrollIntoView({ behavior: "smooth", block: "start" });
  updateActivePageHighlight();
}

function drawRulers() {
  if (!rulersEnabled || !pagesLayout || !pagesLayout.pages.length || !canvasStage) return;
  const page = pagesLayout.pages[Math.min(currentPage, pagesLayout.pages.length - 1)];
  const view = pageViews.get(page.pageIndex);
  if (!view || !rulerTop || !rulerLeft) return;

  const dpr = Math.max(1, window.devicePixelRatio || 1);
  const topW = rulerTop.parentElement ? rulerTop.parentElement.clientWidth - 22 : 800;
  rulerTop.width = Math.max(1, Math.round(topW * dpr));
  rulerTop.height = Math.round(22 * dpr);
  rulerTop.style.width = `${topW}px`;
  rulerTop.style.height = "22px";
  const tctx = getSrgbCanvas2DContext(rulerTop);
  if (tctx) {
    tctx.scale(dpr, dpr);
    tctx.clearRect(0, 0, topW, 22);
    const stageRect = canvasStage.getBoundingClientRect();
    const frameRect = view.frame.getBoundingClientRect();
    const originX = frameRect.left - stageRect.left;
    const pxPerPt = frameRect.width / Math.max(1, page.widthPt);

    tctx.fillStyle = "rgba(148, 163, 184, 0.25)";
    tctx.fillRect(originX, 0, page.leftMarginPt * pxPerPt, 22);
    tctx.fillRect(originX + (page.widthPt - page.rightMarginPt) * pxPerPt, 0, page.rightMarginPt * pxPerPt, 22);

    tctx.strokeStyle = "#64748b";
    tctx.fillStyle = "#475569";
    tctx.font = "9px sans-serif";
    for (let pt = 0; pt <= page.widthPt; pt += 18) {
      const x = originX + pt * pxPerPt;
      const major = pt % 72 === 0;
      tctx.beginPath();
      tctx.moveTo(x, major ? 6 : 14);
      tctx.lineTo(x, 22);
      tctx.stroke();
      if (major) tctx.fillText(String(pt), x + 2, 11);
    }
  }

  const leftH = canvasStage.clientHeight || 600;
  rulerLeft.width = Math.round(22 * dpr);
  rulerLeft.height = Math.max(1, Math.round(leftH * dpr));
  rulerLeft.style.width = "22px";
  rulerLeft.style.height = `${leftH}px`;
  const lctx = getSrgbCanvas2DContext(rulerLeft);
  if (lctx) {
    lctx.scale(dpr, dpr);
    lctx.clearRect(0, 0, 22, leftH);
    const stageRect = canvasStage.getBoundingClientRect();
    const frameRect = view.frame.getBoundingClientRect();
    const originY = frameRect.top - stageRect.top;
    const pxPerPt = frameRect.height / Math.max(1, page.heightPt);

    lctx.fillStyle = "rgba(148, 163, 184, 0.25)";
    lctx.fillRect(0, originY, 22, page.topMarginPt * pxPerPt);
    lctx.fillRect(0, originY + (page.heightPt - page.bottomMarginPt) * pxPerPt, 22, page.bottomMarginPt * pxPerPt);

    lctx.strokeStyle = "#64748b";
    for (let pt = 0; pt <= page.heightPt; pt += 18) {
      const y = originY + pt * pxPerPt;
      const major = pt % 72 === 0;
      lctx.beginPath();
      lctx.moveTo(major ? 6 : 14, y);
      lctx.lineTo(22, y);
      lctx.stroke();
    }
  }
}

function updateOverlays() {
  if (!session || !pagesLayout) return;
  const cssDpi = Math.max(36, Math.min(600, Math.round(96 * zoomScale)));
  for (const view of pageViews.values()) {
    view.selectionLayer.innerHTML = "";
    view.caretEl.hidden = true;
  }

  if (findMatches.length > 0) {
    const scale = cssDpi / 72;
    for (let i = 0; i < findMatches.length; i += 1) {
      const m = findMatches[i];
      const view = pageViews.get(m.pageIndex);
      if (!view) continue;
      const el = document.createElement("div");
      el.className = "find-match-rect";
      el.style.left = `${m.xPt * scale}px`;
      el.style.top = `${m.yPt * scale}px`;
      el.style.width = `${Math.max(4, m.widthPt * scale)}px`;
      el.style.height = `${Math.max(12, m.heightPt * scale)}px`;
      view.selectionLayer.appendChild(el);
    }
  }

  const sel = getSelectionRange();
  if (!sel.collapsed) {
    const selData = session.getSelectionRects(sel.start, sel.end, cssDpi);
    for (const r of selData.rects || []) {
      const view = pageViews.get(r.pageIndex);
      if (!view) continue;
      const el = document.createElement("div");
      el.className = "selection-rect";
      el.style.left = `${r.x}px`;
      el.style.top = `${r.y}px`;
      el.style.width = `${r.width}px`;
      el.style.height = `${r.height}px`;
      view.selectionLayer.appendChild(el);
    }
  }

  const caret = session.getCaretRect(caretUtf16, cssDpi);
  const view = pageViews.get(caret.pageIndex);
  if (view) {
    currentPage = caret.pageIndex;
    view.caretEl.hidden = false;
    view.caretEl.style.left = `${caret.x}px`;
    view.caretEl.style.top = `${caret.y}px`;
    view.caretEl.style.height = `${Math.max(14, caret.height)}px`;

    if (imeProxy && canvasStage) {
      const stageRect = canvasStage.getBoundingClientRect();
      const frameRect = view.frame.getBoundingClientRect();
      imeProxy.style.left = `${frameRect.left - stageRect.left + canvasStage.scrollLeft + caret.x}px`;
      imeProxy.style.top = `${frameRect.top - stageRect.top + canvasStage.scrollTop + caret.y}px`;
    }
  }
}

function updateStatusBar() {
  if (!session) return;
  const st = session.getState();
  if (docTitleEl) docTitleEl.textContent = currentFileName;
  if (dirtyDotEl) dirtyDotEl.hidden = !st.dirty;
  if (btnUndo) btnUndo.disabled = !st.canUndo;
  if (btnRedo) btnRedo.disabled = !st.canRedo;
  if (statusPageEl) statusPageEl.textContent = `Page ${currentPage + 1} / ${Math.max(1, st.pageCount)}`;
  if (statusWordsEl && lastMetadata) {
    statusWordsEl.textContent = `${lastMetadata.counts.words} words · ${st.charCount} chars`;
  }
  const sel = getSelectionRange();
  if (statusCaretEl) {
    statusCaretEl.textContent = sel.collapsed
      ? `Caret ${caretUtf16}`
      : `Sel ${sel.start}..${sel.end} (${sel.end - sel.start})`;
  }
}

function syncFormatInspector() {
  if (!session) return;
  const sel = getSelectionRange();
  const sty = session.getSelectionStyle(sel.start, sel.end);

  const fontSel = /** @type {HTMLSelectElement} */ (document.getElementById("insp-font-family"));
  if (fontSel && sty.fontFamily) {
    if (![...fontSel.options].some((o) => o.value === sty.fontFamily)) {
      const opt = document.createElement("option");
      opt.value = sty.fontFamily;
      opt.textContent = sty.fontFamily;
      fontSel.appendChild(opt);
    }
    fontSel.value = sty.fontFamily;
  }
  const setVal = (id, v) => {
    const el = /** @type {HTMLInputElement | null} */ (document.getElementById(id));
    if (el) el.value = String(v);
  };
  setVal("insp-font-size", Math.round(sty.fontSizePt));
  setVal("insp-text-color", sty.colorHex || "#1f2328");
  if (sty.backgroundHex) setVal("insp-bg-color", sty.backgroundHex);
  setVal("insp-line-spacing", Number(sty.lineSpacing || 1.15).toFixed(2));
  setVal("insp-space-before", Math.round(sty.spaceBeforePt || 0));
  setVal("insp-space-after", Math.round(sty.spaceAfterPt || 6));
  setVal("insp-left-indent", Math.round(sty.leftIndentPt || 0));
  setVal("insp-first-indent", Math.round(sty.firstLineIndentPt || 0));

  document.getElementById("insp-bold")?.classList.toggle("active", Boolean(sty.bold));
  document.getElementById("insp-italic")?.classList.toggle("active", Boolean(sty.italic));
  document.getElementById("insp-underline")?.classList.toggle("active", Boolean(sty.underline));
  document.getElementById("insp-strike")?.classList.toggle("active", Boolean(sty.strikethru));
  document.getElementById("btn-fmt-bold")?.classList.toggle("active", Boolean(sty.bold));
  document.getElementById("btn-fmt-italic")?.classList.toggle("active", Boolean(sty.italic));
  document.getElementById("btn-fmt-underline")?.classList.toggle("active", Boolean(sty.underline));

  for (const btn of document.querySelectorAll(".align-btn")) {
    btn.classList.toggle("active", btn.getAttribute("data-align") === sty.alignment);
  }
}

function syncDocumentAndReviewInspectors() {
  if (!session) return;
  lastMetadata = session.getDocumentMetadata();
  const ps = lastMetadata.pageSetup;

  const fontSel = /** @type {HTMLSelectElement} */ (document.getElementById("insp-font-family"));
  if (fontSel && Array.isArray(lastMetadata.registeredFonts)) {
    for (const fam of lastMetadata.registeredFonts) {
      if (![...fontSel.options].some((o) => o.value === fam)) {
        const opt = document.createElement("option");
        opt.value = fam;
        opt.textContent = fam;
        fontSel.appendChild(opt);
      }
    }
  }

  const setVal = (id, v) => {
    const el = /** @type {HTMLInputElement | HTMLSelectElement | null} */ (document.getElementById(id));
    if (el) el.value = String(v);
  };
  setVal("doc-paper", ps.paperId || "iso-a4");
  setVal("doc-orientation", ps.pageWidthPt > ps.pageHeightPt ? "landscape" : "portrait");
  setVal("doc-mode", lastMetadata.documentMode || "word_processing");
  const facingCb = /** @type {HTMLInputElement} */ (document.getElementById("doc-facing"));
  if (facingCb) facingCb.checked = Boolean(lastMetadata.facingPages);
  setVal("doc-margin-top", Math.round(ps.topMarginPt));
  setVal("doc-margin-bottom", Math.round(ps.bottomMarginPt));
  setVal("doc-margin-left", Math.round(ps.leftMarginPt));
  setVal("doc-margin-right", Math.round(ps.rightMarginPt));
  setVal("doc-header", ps.headerText || "");
  setVal("doc-footer", ps.footerText || "");

  const tableSec = document.getElementById("insp-table-section");
  const tableSel = /** @type {HTMLSelectElement} */ (document.getElementById("insp-table-idx"));
  if (tableSec && tableSel) {
    if (lastMetadata.tables.length > 0) {
      tableSec.hidden = false;
      tableSel.innerHTML = "";
      for (const tbl of lastMetadata.tables) {
        const opt = document.createElement("option");
        opt.value = String(tbl.index);
        opt.textContent = `${tbl.name || `Table ${tbl.index + 1}`} (${tbl.rows}×${tbl.cols})`;
        tableSel.appendChild(opt);
      }
    } else {
      tableSec.hidden = true;
    }
  }

  const tocList = document.getElementById("toc-list");
  const tocCount = document.getElementById("toc-count");
  if (tocCount) tocCount.textContent = String(lastMetadata.tocEntries.length);
  if (tocList) {
    tocList.innerHTML = "";
    for (const ent of lastMetadata.tocEntries) {
      const li = document.createElement("li");
      li.className = "review-item clickable";
      const spanTitle = document.createElement("span");
      spanTitle.textContent = `${"· ".repeat(Math.max(0, ent.level - 1))}${ent.title}`;
      const spanPage = document.createElement("span");
      spanPage.className = "muted";
      spanPage.textContent = ent.pageLabel || String(ent.targetPageIndex + 1);
      li.append(spanTitle, spanPage);
      li.addEventListener("click", () => scrollToPage(ent.targetPageIndex));
      tocList.appendChild(li);
    }
  }

  const fnList = document.getElementById("footnote-list");
  const fnCount = document.getElementById("footnote-count");
  if (fnCount) fnCount.textContent = String(lastMetadata.footnotes.length);
  if (fnList) {
    fnList.innerHTML = "";
    for (const fn of lastMetadata.footnotes) {
      const li = document.createElement("li");
      li.className = "review-item";
      const txt = document.createElement("span");
      txt.textContent = `[${fn.number}] ${fn.text}`;
      const del = document.createElement("button");
      del.type = "button";
      del.className = "btn";
      del.textContent = "Del";
      del.addEventListener("click", () => {
        runAction(() => {
          session.deleteFootnote(fn.anchorUtf16);
          embedBridge?.emitDocumentChanged("studio.deleteFootnote");
          void refreshAll();
        });
      });
      li.append(txt, del);
      fnList.appendChild(li);
    }
  }

  const tcList = document.getElementById("tracked-list");
  const tcCount = document.getElementById("tracked-count");
  if (tcCount) tcCount.textContent = String(lastMetadata.trackedChanges.length);
  if (tcList) {
    tcList.innerHTML = "";
    for (const tc of lastMetadata.trackedChanges) {
      const li = document.createElement("li");
      li.className = "review-item";
      li.textContent = `${tc.kind}: ${tc.text}`;
      tcList.appendChild(li);
    }
  }

  const cmList = document.getElementById("comment-list");
  const cmCount = document.getElementById("comment-count");
  if (cmCount) cmCount.textContent = String(lastMetadata.comments.length);
  if (cmList) {
    cmList.innerHTML = "";
    for (const cm of lastMetadata.comments) {
      const li = document.createElement("li");
      li.className = "review-item";
      li.textContent = `${cm.author ? `${cm.author}: ` : ""}${cm.text}`;
      cmList.appendChild(li);
    }
  }
}

async function refreshAll(rebuildDom = false) {
  if (!session) return;
  const t0 = performance.now();
  const nextLayout = session.getPagesLayout();
  const needsRebuild =
    rebuildDom ||
    !pagesLayout ||
    pagesLayout.pageCount !== nextLayout.pageCount ||
    pageViews.size !== nextLayout.pageCount;
  pagesLayout = nextLayout;
  currentPage = Math.max(0, Math.min(pagesLayout.pageCount - 1, currentPage));
  zoomScale = computeZoomScale();

  if (needsRebuild) {
    buildViewportDom();
  }
  let summary = "";
  for (let i = 0; i < pagesLayout.pageCount; i += 1) {
    summary = await renderSinglePageView(i);
  }
  renderThumbnails();
  syncDocumentAndReviewInspectors();
  syncFormatInspector();
  updateOverlays();
  updateActivePageHighlight();
  drawRulers();
  setStatus(`${summary} · ${Math.round(zoomScale * 100)}% (${(performance.now() - t0).toFixed(1)} ms)`);
}

function applyQuickToggleFormat(prop) {
  if (!session) return;
  runAction(() => {
    const sel = getSelectionRange();
    if (sel.collapsed) {
      throw new Error("Select text on the page canvas before applying character formatting.");
    }
    const cur = session.getSelectionStyle(sel.start, sel.end);
    session.applyCharacterStyle({
      startUtf16: sel.start,
      endUtf16: sel.end,
      [prop]: !cur[prop],
    });
    embedBridge?.emitDocumentChanged(`studio.format.${prop}`);
    void refreshAll();
  });
}

async function openFileObject(file) {
  if (!file || !session) return;
  const bytes = new Uint8Array(await file.arrayBuffer());
  const lower = file.name.toLowerCase();

  if (lower.endsWith(".docx")) {
    session.importDocx(bytes);
    currentFileName = file.name.replace(/\.docx$/i, ".pages");
  } else if (lower.endsWith(".html") || lower.endsWith(".htm")) {
    const html = new TextDecoder("utf-8").decode(bytes);
    session.importHtml(html);
    currentFileName = file.name.replace(/\.html?$/i, ".pages");
  } else if (lower.endsWith(".epub")) {
    session.importEpub(bytes);
    currentFileName = file.name.replace(/\.epub$/i, ".pages");
  } else if (lower.endsWith(".template")) {
    session.openTemplateBytes(bytes);
    currentFileName = file.name.replace(/\.template$/i, ".pages");
  } else {
    const info = session.inspectBytes(bytes);
    if (info.encrypted) {
      pendingEncryptedFile = { bytes, name: file.name };
      if (pwOpenHint) {
        pwOpenHint.textContent = info.passwordHint
          ? `Password hint: ${info.passwordHint}`
          : "This .pages archive is encrypted (.iwpv2). Enter password to unlock.";
      }
      if (pwOpenError) pwOpenError.hidden = true;
      if (pwOpenInput) pwOpenInput.value = "";
      if (modalPwOpen) modalPwOpen.hidden = false;
      pwOpenInput?.focus();
      return;
    }
    session.openBytes(bytes);
    currentFileName = file.name;
  }

  currentPage = 0;
  caretUtf16 = 0;
  selectionAnchor = 0;
  selectionFocus = 0;
  findMatches = [];
  await refreshAll(true);
}

function runFind() {
  if (!session || !findInput) return;
  const q = findInput.value;
  if (!q) {
    findMatches = [];
    activeFindIndex = -1;
    if (findCountEl) findCountEl.textContent = "0 / 0";
    updateOverlays();
    return;
  }
  const res = session.findText(q, Boolean(findCase?.checked));
  findMatches = res.matches || [];
  activeFindIndex = findMatches.length > 0 ? 0 : -1;
  jumpToActiveFindMatch();
}

function jumpToActiveFindMatch() {
  if (findCountEl) {
    findCountEl.textContent = findMatches.length
      ? `${activeFindIndex + 1} / ${findMatches.length}`
      : "0 / 0";
  }
  if (activeFindIndex >= 0 && findMatches[activeFindIndex]) {
    const m = findMatches[activeFindIndex];
    selectionAnchor = m.startUtf16;
    selectionFocus = m.endUtf16;
    caretUtf16 = m.endUtf16;
    session.setCaretUtf16(caretUtf16);
    scrollToPage(m.pageIndex);
  }
  updateOverlays();
  updateStatusBar();
}

function bindImeAndKeyboard() {
  if (!imeProxy) return;

  imeProxy.addEventListener("compositionstart", () => {
    if (!session) return;
    const sel = getSelectionRange();
    if (!sel.collapsed) {
      session.replaceUtf16(sel.start, sel.end, "");
      caretUtf16 = sel.start;
      selectionAnchor = sel.start;
      selectionFocus = sel.start;
    }
    imeComposing = true;
    imeStart = caretUtf16;
  });

  imeProxy.addEventListener("compositionupdate", (ev) => {
    if (!session || !imeComposing) return;
    runAction(() => {
      const nextCaret = session.setImeComposition(true, imeStart, caretUtf16, ev.data || "");
      caretUtf16 = nextCaret;
      selectionAnchor = nextCaret;
      selectionFocus = nextCaret;
      void refreshAll();
    });
  });

  imeProxy.addEventListener("compositionend", (ev) => {
    if (!session) return;
    imeComposing = false;
    imeProxy.value = "";
    runAction(() => {
      const nextCaret = session.setImeComposition(false, imeStart, caretUtf16, ev.data || "");
      caretUtf16 = nextCaret;
      selectionAnchor = nextCaret;
      selectionFocus = nextCaret;
      embedBridge?.emitDocumentChanged("studio.imeCommit");
      void refreshAll();
    });
  });

  imeProxy.addEventListener("input", () => {
    if (!session || imeComposing) return;
    const inserted = imeProxy.value;
    imeProxy.value = "";
    if (!inserted) return;
    runAction(() => {
      const sel = getSelectionRange();
      if (!sel.collapsed) {
        session.replaceUtf16(sel.start, sel.end, inserted);
        caretUtf16 = sel.start + inserted.length;
      } else {
        session.typeCoalescedUtf16(caretUtf16, inserted);
        caretUtf16 += inserted.length;
      }
      selectionAnchor = caretUtf16;
      selectionFocus = caretUtf16;
      embedBridge?.emitDocumentChanged("studio.type");
      void refreshAll();
    });
  });

  imeProxy.addEventListener("copy", (ev) => {
    if (!session) return;
    const sel = getSelectionRange();
    if (sel.collapsed) return;
    ev.preventDefault();
    const txt = session.readUtf16Range(sel.start, sel.end);
    ev.clipboardData?.setData("text/plain", txt);
  });

  imeProxy.addEventListener("cut", (ev) => {
    if (!session) return;
    const sel = getSelectionRange();
    if (sel.collapsed) return;
    ev.preventDefault();
    const txt = session.readUtf16Range(sel.start, sel.end);
    ev.clipboardData?.setData("text/plain", txt);
    session.replaceUtf16(sel.start, sel.end, "");
    caretUtf16 = sel.start;
    selectionAnchor = sel.start;
    selectionFocus = sel.start;
    embedBridge?.emitDocumentChanged("studio.cut");
    void refreshAll();
  });

  imeProxy.addEventListener("paste", (ev) => {
    if (!session) return;
    const txt = ev.clipboardData?.getData("text/plain");
    if (!txt) return;
    ev.preventDefault();
    const sel = getSelectionRange();
    session.replaceUtf16(sel.start, sel.end, txt);
    caretUtf16 = sel.start + txt.length;
    selectionAnchor = caretUtf16;
    selectionFocus = caretUtf16;
    embedBridge?.emitDocumentChanged("studio.paste");
    void refreshAll();
  });

  window.addEventListener("keydown", (ev) => {
    if (!session) return;
    const targetTag = ev.target instanceof HTMLElement ? ev.target.tagName : "";
    const inFormControl =
      ev.target !== imeProxy &&
      (targetTag === "INPUT" || targetTag === "TEXTAREA" || targetTag === "SELECT");

    const mod = ev.metaKey || ev.ctrlKey;
    const key = ev.key.toLowerCase();

    if (mod) {
      if (key === "s") {
        ev.preventDefault();
        if (embedBridge?.port) {
          embedBridge.emitShellShortcut("Mod+S");
        } else {
          runAction(() => downloadBlob(session.exportPages(), "application/vnd.apple.pages", currentFileName));
        }
        return;
      }
      if (key === "o") {
        ev.preventDefault();
        if (embedBridge?.port) {
          embedBridge.emitShellShortcut("Mod+O");
        } else {
          fileInput?.click();
        }
        return;
      }
      if (key === "p") {
        ev.preventDefault();
        if (embedBridge?.port) {
          embedBridge.emitShellShortcut("Mod+P");
        } else {
          window.print();
        }
        return;
      }
      if (key === "f" || key === "h") {
        ev.preventDefault();
        if (findBar) findBar.hidden = false;
        findInput?.focus();
        findInput?.select();
        return;
      }
      if (key === "=" || key === "+") {
        ev.preventDefault();
        stepZoom(0.25);
        return;
      }
      if (key === "-") {
        ev.preventDefault();
        stepZoom(-0.25);
        return;
      }
      if (key === "0") {
        ev.preventDefault();
        setZoomMode("1");
        return;
      }
      if (!inFormControl) {
        if (key === "z" && !ev.shiftKey) {
          ev.preventDefault();
          runAction(() => {
            session.undo();
            embedBridge?.emitDocumentChanged("studio.undo");
            void refreshAll();
          });
          return;
        }
        if ((key === "z" && ev.shiftKey) || key === "y") {
          ev.preventDefault();
          runAction(() => {
            session.redo();
            embedBridge?.emitDocumentChanged("studio.redo");
            void refreshAll();
          });
          return;
        }
        if (key === "b") {
          ev.preventDefault();
          applyQuickToggleFormat("bold");
          return;
        }
        if (key === "i") {
          ev.preventDefault();
          applyQuickToggleFormat("italic");
          return;
        }
        if (key === "u") {
          ev.preventDefault();
          applyQuickToggleFormat("underline");
          return;
        }
        if (key === "a") {
          ev.preventDefault();
          const st = session.getState();
          selectionAnchor = 0;
          selectionFocus = st.charCount;
          caretUtf16 = st.charCount;
          session.setCaretUtf16(caretUtf16);
          updateOverlays();
          updateStatusBar();
          return;
        }
      }
    }

    if (inFormControl || imeComposing) return;

    if (ev.key === "Backspace") {
      ev.preventDefault();
      runAction(() => {
        const sel = getSelectionRange();
        if (!sel.collapsed) {
          session.replaceUtf16(sel.start, sel.end, "");
          caretUtf16 = sel.start;
        } else if (caretUtf16 > 0) {
          session.replaceUtf16(caretUtf16 - 1, caretUtf16, "");
          caretUtf16 -= 1;
        } else {
          return;
        }
        selectionAnchor = caretUtf16;
        selectionFocus = caretUtf16;
        embedBridge?.emitDocumentChanged("studio.backspace");
        void refreshAll();
      });
    } else if (ev.key === "Delete") {
      ev.preventDefault();
      runAction(() => {
        const st = session.getState();
        const sel = getSelectionRange();
        if (!sel.collapsed) {
          session.replaceUtf16(sel.start, sel.end, "");
          caretUtf16 = sel.start;
        } else if (caretUtf16 < st.charCount) {
          session.replaceUtf16(caretUtf16, caretUtf16 + 1, "");
        } else {
          return;
        }
        selectionAnchor = caretUtf16;
        selectionFocus = caretUtf16;
        embedBridge?.emitDocumentChanged("studio.delete");
        void refreshAll();
      });
    } else if (ev.key === "Enter") {
      ev.preventDefault();
      runAction(() => {
        const sel = getSelectionRange();
        session.replaceUtf16(sel.start, sel.end, "\n");
        caretUtf16 = sel.start + 1;
        selectionAnchor = caretUtf16;
        selectionFocus = caretUtf16;
        embedBridge?.emitDocumentChanged("studio.enter");
        void refreshAll();
      });
    } else if (ev.key === "Tab") {
      ev.preventDefault();
      runAction(() => {
        const sel = getSelectionRange();
        session.replaceUtf16(sel.start, sel.end, "\t");
        caretUtf16 = sel.start + 1;
        selectionAnchor = caretUtf16;
        selectionFocus = caretUtf16;
        embedBridge?.emitDocumentChanged("studio.tab");
        void refreshAll();
      });
    } else if (ev.key === "ArrowLeft") {
      ev.preventDefault();
      setCaretAndSelection(caretUtf16 - 1, ev.shiftKey);
    } else if (ev.key === "ArrowRight") {
      ev.preventDefault();
      setCaretAndSelection(caretUtf16 + 1, ev.shiftKey);
    } else if (ev.key === "Home") {
      ev.preventDefault();
      setCaretAndSelection(0, ev.shiftKey);
    } else if (ev.key === "End") {
      ev.preventDefault();
      setCaretAndSelection(session.getState().charCount, ev.shiftKey);
    } else if (ev.key === "PageDown") {
      ev.preventDefault();
      scrollToPage(currentPage + 1);
    } else if (ev.key === "PageUp") {
      ev.preventDefault();
      scrollToPage(currentPage - 1);
    } else if (ev.key === "Escape" && findBar && !findBar.hidden) {
      findBar.hidden = true;
      findMatches = [];
      updateOverlays();
    }
  });
}

function setZoomMode(mode) {
  zoomMode = mode;
  if (zoomSelect) {
    if ([...zoomSelect.options].some((o) => o.value === mode)) {
      zoomSelect.value = mode;
    }
  }
  void refreshAll();
}

function stepZoom(delta) {
  const next = Math.max(0.25, Math.min(4.0, Math.round((zoomScale + delta) * 20) / 20));
  setZoomMode(String(next));
}

function bindToolbarAndInspector() {
  document.getElementById("btn-dismiss-error")?.addEventListener("click", clearError);

  document.getElementById("btn-toggle-thumbs")?.addEventListener("click", () => {
    if (sidebarLeft) sidebarLeft.hidden = !sidebarLeft.hidden;
    void refreshAll();
  });

  document.getElementById("btn-toggle-inspector")?.addEventListener("click", () => {
    if (inspectorRight) inspectorRight.hidden = !inspectorRight.hidden;
    void refreshAll();
  });

  fileInput?.addEventListener("change", () => {
    const f = fileInput.files && fileInput.files[0];
    fileInput.value = "";
    if (f) void runAsyncAction(() => openFileObject(f));
  });

  document.getElementById("btn-blank")?.addEventListener("click", () => {
    runAction(() => {
      session.createBlank();
      currentFileName = "Untitled.pages";
      currentPage = 0;
      caretUtf16 = 0;
      selectionAnchor = 0;
      selectionFocus = 0;
      findMatches = [];
      embedBridge?.emitDocumentChanged("studio.newBlank");
      void refreshAll(true);
    });
  });

  document.getElementById("btn-sample")?.addEventListener("click", () => {
    runAction(() => {
      session.createSample();
      currentFileName = "Sample.pages";
      currentPage = 0;
      caretUtf16 = 0;
      selectionAnchor = 0;
      selectionFocus = 0;
      findMatches = [];
      embedBridge?.emitDocumentChanged("studio.newSample");
      void refreshAll(true);
    });
  });

  document.getElementById("btn-save-pages")?.addEventListener("click", () => {
    runAction(() => {
      downloadBlob(session.exportPages(), "application/vnd.apple.pages", currentFileName);
      updateStatusBar();
    });
  });

  document.getElementById("btn-save-encrypted")?.addEventListener("click", () => {
    if (pwSaveInput) pwSaveInput.value = "";
    if (pwSaveHint) pwSaveHint.value = "";
    if (pwSaveError) pwSaveError.hidden = true;
    if (modalPwSave) modalPwSave.hidden = false;
    pwSaveInput?.focus();
  });

  exportSelect?.addEventListener("change", () => {
    const fmt = exportSelect.value;
    exportSelect.value = "";
    if (!fmt || !session) return;
    runAction(() => {
      const base = baseFileNameWithoutExt();
      if (fmt === "pdf") {
        downloadBlob(session.exportPdf(), "application/pdf", `${base}.pdf`);
      } else if (fmt === "docx") {
        downloadBlob(
          session.exportDocx(),
          "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
          `${base}.docx`
        );
      } else if (fmt === "epub") {
        downloadBlob(session.exportEpub(), "application/epub+zip", `${base}.epub`);
      } else if (fmt === "html") {
        downloadBlob(session.exportHtml(), "text/html; charset=utf-8", `${base}.html`);
      } else if (fmt === "markdown") {
        const md = session.exportMarkdown();
        downloadBlob(new TextEncoder().encode(md), "text/markdown; charset=utf-8", `${base}.md`);
      } else if (fmt === "png") {
        downloadBlob(session.exportPng(currentPage, 144), "image/png", `${base}-p${currentPage + 1}.png`);
      }
    });
  });

  btnUndo?.addEventListener("click", () => {
    runAction(() => {
      session.undo();
      embedBridge?.emitDocumentChanged("studio.undo");
      void refreshAll();
    });
  });

  btnRedo?.addEventListener("click", () => {
    runAction(() => {
      session.redo();
      embedBridge?.emitDocumentChanged("studio.redo");
      void refreshAll();
    });
  });

  document.getElementById("btn-fmt-bold")?.addEventListener("click", () => applyQuickToggleFormat("bold"));
  document.getElementById("btn-fmt-italic")?.addEventListener("click", () => applyQuickToggleFormat("italic"));
  document.getElementById("btn-fmt-underline")?.addEventListener("click", () => applyQuickToggleFormat("underline"));
  document.getElementById("insp-bold")?.addEventListener("click", () => applyQuickToggleFormat("bold"));
  document.getElementById("insp-italic")?.addEventListener("click", () => applyQuickToggleFormat("italic"));
  document.getElementById("insp-underline")?.addEventListener("click", () => applyQuickToggleFormat("underline"));
  document.getElementById("insp-strike")?.addEventListener("click", () => applyQuickToggleFormat("strikethru"));

  document.getElementById("btn-find")?.addEventListener("click", () => {
    if (!findBar) return;
    findBar.hidden = !findBar.hidden;
    if (!findBar.hidden) {
      findInput?.focus();
      findInput?.select();
    } else {
      findMatches = [];
      updateOverlays();
    }
  });
  findInput?.addEventListener("input", () => runAction(runFind));
  findCase?.addEventListener("change", () => runAction(runFind));
  document.getElementById("btn-find-next")?.addEventListener("click", () => {
    if (!findMatches.length) return;
    activeFindIndex = (activeFindIndex + 1) % findMatches.length;
    jumpToActiveFindMatch();
  });
  document.getElementById("btn-find-prev")?.addEventListener("click", () => {
    if (!findMatches.length) return;
    activeFindIndex = (activeFindIndex - 1 + findMatches.length) % findMatches.length;
    jumpToActiveFindMatch();
  });
  document.getElementById("btn-replace-one")?.addEventListener("click", () => {
    runAction(() => {
      if (activeFindIndex < 0 || !findMatches[activeFindIndex]) return;
      const m = findMatches[activeFindIndex];
      const rep = replaceInput?.value || "";
      session.replaceUtf16(m.startUtf16, m.endUtf16, rep);
      embedBridge?.emitDocumentChanged("studio.replace");
      runFind();
      void refreshAll();
    });
  });
  document.getElementById("btn-replace-all")?.addEventListener("click", () => {
    runAction(() => {
      if (!findMatches.length) return;
      const rep = replaceInput?.value || "";
      for (let i = findMatches.length - 1; i >= 0; i -= 1) {
        session.replaceUtf16(findMatches[i].startUtf16, findMatches[i].endUtf16, rep);
      }
      embedBridge?.emitDocumentChanged("studio.replaceAll");
      runFind();
      void refreshAll();
    });
  });
  document.getElementById("btn-find-close")?.addEventListener("click", () => {
    if (findBar) findBar.hidden = true;
    findMatches = [];
    updateOverlays();
  });

  document.getElementById("btn-zoom-out")?.addEventListener("click", () => stepZoom(-0.25));
  document.getElementById("btn-zoom-in")?.addEventListener("click", () => stepZoom(0.25));
  zoomSelect?.addEventListener("change", () => setZoomMode(zoomSelect.value));

  canvasStage?.addEventListener(
    "wheel",
    (ev) => {
      if (ev.ctrlKey || ev.metaKey) {
        ev.preventDefault();
        stepZoom(ev.deltaY < 0 ? 0.1 : -0.1);
      }
    },
    { passive: false }
  );
  canvasStage?.addEventListener("scroll", drawRulers);

  btnSpread?.addEventListener("click", () => {
    spreadEnabled = !spreadEnabled;
    btnSpread.classList.toggle("active", spreadEnabled);
    void refreshAll(true);
  });

  btnRulers?.addEventListener("click", () => {
    rulersEnabled = !rulersEnabled;
    btnRulers.classList.toggle("active", rulersEnabled);
    if (rulerTopWrap) rulerTopWrap.hidden = !rulersEnabled;
    if (rulerLeft) rulerLeft.hidden = !rulersEnabled;
    void refreshAll();
  });

  modeSelect?.addEventListener("change", () => {
    renderMode = modeSelect.value;
    void refreshAll();
  });

  for (const tabBtn of document.querySelectorAll(".tab-btn")) {
    tabBtn.addEventListener("click", () => {
      activeTab = tabBtn.getAttribute("data-tab") || "format";
      for (const b of document.querySelectorAll(".tab-btn")) {
        const isAct = b === tabBtn;
        b.classList.toggle("active", isAct);
        b.setAttribute("aria-selected", String(isAct));
      }
      for (const name of ["format", "document", "review"]) {
        const pane = document.getElementById(`tab-${name}`);
        if (pane) pane.hidden = name !== activeTab;
      }
    });
  }

  document.getElementById("btn-apply-char-style")?.addEventListener("click", () => {
    runAction(() => {
      const sel = getSelectionRange();
      if (sel.collapsed) {
        throw new Error("Select text on the page canvas first.");
      }
      const fontFamily = /** @type {HTMLSelectElement} */ (document.getElementById("insp-font-family")).value;
      const fontSizePt = Number(/** @type {HTMLInputElement} */ (document.getElementById("insp-font-size")).value);
      const colorHex = /** @type {HTMLInputElement} */ (document.getElementById("insp-text-color")).value;
      const backgroundHex = /** @type {HTMLInputElement} */ (document.getElementById("insp-bg-color")).value;
      session.applyCharacterStyle({
        startUtf16: sel.start,
        endUtf16: sel.end,
        fontFamily,
        fontSizePt,
        colorHex,
        backgroundHex,
      });
      embedBridge?.emitDocumentChanged("studio.charStyle");
      void refreshAll();
    });
  });

  for (const alignBtn of document.querySelectorAll(".align-btn")) {
    alignBtn.addEventListener("click", () => {
      const alignment = alignBtn.getAttribute("data-align") || "left";
      runAction(() => {
        session.setParagraphStyle({ utf16Offset: caretUtf16, alignment });
        embedBridge?.emitDocumentChanged("studio.align");
        void refreshAll();
      });
    });
  }

  document.getElementById("btn-apply-para-style")?.addEventListener("click", () => {
    runAction(() => {
      const lineSpacing = Number(/** @type {HTMLInputElement} */ (document.getElementById("insp-line-spacing")).value);
      const spaceBeforePt = Number(/** @type {HTMLInputElement} */ (document.getElementById("insp-space-before")).value);
      const spaceAfterPt = Number(/** @type {HTMLInputElement} */ (document.getElementById("insp-space-after")).value);
      const leftIndentPt = Number(/** @type {HTMLInputElement} */ (document.getElementById("insp-left-indent")).value);
      const firstLineIndentPt = Number(/** @type {HTMLInputElement} */ (document.getElementById("insp-first-indent")).value);
      const columns = Number(/** @type {HTMLInputElement} */ (document.getElementById("insp-columns")).value);
      const showColumnRule = /** @type {HTMLInputElement} */ (document.getElementById("insp-col-rule")).checked;
      session.setParagraphStyle({
        utf16Offset: caretUtf16,
        lineSpacing,
        spaceBeforePt,
        spaceAfterPt,
        leftIndentPt,
        firstLineIndentPt,
        columns,
        showColumnRule,
      });
      embedBridge?.emitDocumentChanged("studio.paraStyle");
      void refreshAll();
    });
  });

  document.getElementById("btn-apply-table-cell")?.addEventListener("click", () => {
    runAction(() => {
      const tableIndex = Number(/** @type {HTMLSelectElement} */ (document.getElementById("insp-table-idx")).value);
      const row = Number(/** @type {HTMLInputElement} */ (document.getElementById("insp-table-row")).value);
      const col = Number(/** @type {HTMLInputElement} */ (document.getElementById("insp-table-col")).value);
      const rawVal = /** @type {HTMLInputElement} */ (document.getElementById("insp-table-val")).value;
      const numeric = rawVal.trim() !== "" && Number.isFinite(Number(rawVal));
      session.mutateTableCell(
        numeric ? { tableIndex, row, col, number: Number(rawVal) } : { tableIndex, row, col, text: rawVal }
      );
      embedBridge?.emitDocumentChanged("studio.tableCell");
      void refreshAll();
    });
  });

  document.getElementById("btn-doc-bg-clear")?.addEventListener("click", () => {
    runAction(() => {
      const el = /** @type {HTMLInputElement} */ (document.getElementById("doc-bg-color"));
      if (el) el.value = "#ffffff";
      session.setPageSetup({ sectionBackgroundHex: null });
      embedBridge?.emitDocumentChanged("studio.pageSetup");
      void refreshAll();
    });
  });

  document.getElementById("btn-apply-page-setup")?.addEventListener("click", () => {
    runAction(() => {
      const paperId = /** @type {HTMLSelectElement} */ (document.getElementById("doc-paper")).value;
      const landscape = /** @type {HTMLSelectElement} */ (document.getElementById("doc-orientation")).value === "landscape";
      const documentMode = /** @type {HTMLSelectElement} */ (document.getElementById("doc-mode")).value;
      const facingPages = /** @type {HTMLInputElement} */ (document.getElementById("doc-facing")).checked;
      const topMarginPt = Number(/** @type {HTMLInputElement} */ (document.getElementById("doc-margin-top")).value);
      const bottomMarginPt = Number(/** @type {HTMLInputElement} */ (document.getElementById("doc-margin-bottom")).value);
      const leftMarginPt = Number(/** @type {HTMLInputElement} */ (document.getElementById("doc-margin-left")).value);
      const rightMarginPt = Number(/** @type {HTMLInputElement} */ (document.getElementById("doc-margin-right")).value);
      const headerText = /** @type {HTMLInputElement} */ (document.getElementById("doc-header")).value;
      const footerText = /** @type {HTMLInputElement} */ (document.getElementById("doc-footer")).value;
      const bgHex = /** @type {HTMLInputElement} */ (document.getElementById("doc-bg-color")).value;
      session.setPageSetup({
        paperId,
        landscape,
        documentMode,
        facingPages,
        topMarginPt,
        bottomMarginPt,
        leftMarginPt,
        rightMarginPt,
        headerText,
        footerText,
        sectionBackgroundHex: bgHex.toLowerCase() === "#ffffff" ? null : bgHex,
      });
      spreadEnabled = facingPages;
      btnSpread?.classList.toggle("active", spreadEnabled);
      embedBridge?.emitDocumentChanged("studio.pageSetup");
      void refreshAll(true);
    });
  });

  document.getElementById("btn-insert-link")?.addEventListener("click", () => {
    runAction(() => {
      const sel = getSelectionRange();
      const url = /** @type {HTMLInputElement} */ (document.getElementById("insert-link-url")).value.trim();
      if (sel.collapsed || !url) throw new Error("Select text and enter a URL first.");
      session.insertHyperlink(sel.start, sel.end, url);
      embedBridge?.emitDocumentChanged("studio.insertLink");
      void refreshAll();
    });
  });

  document.getElementById("btn-insert-footnote")?.addEventListener("click", () => {
    runAction(() => {
      const input = /** @type {HTMLInputElement} */ (document.getElementById("insert-footnote-text"));
      const txt = input.value.trim();
      if (!txt) throw new Error("Enter footnote text first.");
      session.insertFootnote(caretUtf16, txt);
      input.value = "";
      embedBridge?.emitDocumentChanged("studio.insertFootnote");
      void refreshAll();
    });
  });

  document.getElementById("btn-insert-toc")?.addEventListener("click", () => {
    runAction(() => {
      session.insertToc("Table of Contents", 0);
      embedBridge?.emitDocumentChanged("studio.insertToc");
      void refreshAll(true);
    });
  });

  document.getElementById("btn-accept-changes")?.addEventListener("click", () => {
    runAction(() => {
      session.resolveTrackedChanges(true);
      embedBridge?.emitDocumentChanged("studio.acceptTrackedChanges");
      void refreshAll();
    });
  });

  document.getElementById("btn-reject-changes")?.addEventListener("click", () => {
    runAction(() => {
      session.resolveTrackedChanges(false);
      embedBridge?.emitDocumentChanged("studio.rejectTrackedChanges");
      void refreshAll();
    });
  });

  document.getElementById("btn-pw-open-cancel")?.addEventListener("click", () => {
    pendingEncryptedFile = null;
    if (pwOpenInput) pwOpenInput.value = "";
    if (modalPwOpen) modalPwOpen.hidden = true;
  });
  document.getElementById("btn-pw-open-submit")?.addEventListener("click", () => {
    if (!pendingEncryptedFile || !session) return;
    const pw = pwOpenInput?.value || "";
    if (pwOpenInput) pwOpenInput.value = "";
    try {
      session.openBytesWithPassword(pendingEncryptedFile.bytes, pw);
      currentFileName = pendingEncryptedFile.name;
      pendingEncryptedFile = null;
      if (modalPwOpen) modalPwOpen.hidden = true;
      currentPage = 0;
      caretUtf16 = 0;
      selectionAnchor = 0;
      selectionFocus = 0;
      void refreshAll(true);
    } catch (err) {
      if (pwOpenError) {
        pwOpenError.textContent = err instanceof Error ? err.message : String(err);
        pwOpenError.hidden = false;
      }
    }
  });

  document.getElementById("btn-pw-save-cancel")?.addEventListener("click", () => {
    if (pwSaveInput) pwSaveInput.value = "";
    if (modalPwSave) modalPwSave.hidden = true;
  });
  document.getElementById("btn-pw-save-submit")?.addEventListener("click", () => {
    if (!session) return;
    const pw = pwSaveInput?.value || "";
    if (pwSaveInput) pwSaveInput.value = "";
    if (!pw) {
      if (pwSaveError) {
        pwSaveError.textContent = "Password cannot be empty.";
        pwSaveError.hidden = false;
      }
      return;
    }
    try {
      const enc = session.saveEncryptedPages(pw, pwSaveHint?.value || "");
      if (modalPwSave) modalPwSave.hidden = true;
      downloadBlob(enc, "application/vnd.apple.pages", currentFileName);
      updateStatusBar();
    } catch (err) {
      if (pwSaveError) {
        pwSaveError.textContent = err instanceof Error ? err.message : String(err);
        pwSaveError.hidden = false;
      }
    }
  });

  window.addEventListener("dragover", (ev) => {
    ev.preventDefault();
    if (dropOverlay) dropOverlay.hidden = false;
  });
  window.addEventListener("dragleave", (ev) => {
    if (ev.target === dropOverlay && dropOverlay) dropOverlay.hidden = true;
  });
  window.addEventListener("drop", (ev) => {
    ev.preventDefault();
    if (dropOverlay) dropOverlay.hidden = true;
    const f = ev.dataTransfer?.files && ev.dataTransfer.files[0];
    if (f) void runAsyncAction(() => openFileObject(f));
  });

  window.addEventListener("resize", () => {
    if (zoomMode === "fit-width" || zoomMode === "fit-page") {
      void refreshAll();
    } else {
      drawRulers();
    }
  });
}

async function boot() {
  try {
    wasmMod = await loadPgx2Wasm("./dist/pgx2_wasm.wasm");
    session = wasmMod.createSession();
    const bundledCount = await loadBundledFonts();
    session.createBlank();

    embedBridge = new Pgx2EmbedBridge({
      runtime: session,
      onChromeSet(chrome) {
        if (toolbar && typeof chrome.toolbar === "boolean") toolbar.hidden = !chrome.toolbar;
        if (sidebarLeft && typeof chrome.sidebar === "boolean") sidebarLeft.hidden = !chrome.sidebar;
        if (statusbar && typeof chrome.statusbar === "boolean") statusbar.hidden = !chrome.statusbar;
        if (inspectorRight && typeof chrome.inspector === "boolean") inspectorRight.hidden = !chrome.inspector;
        void refreshAll();
      },
      onShellContext(ctx) {
        if (typeof ctx.theme === "string") {
          document.documentElement.dataset.theme = ctx.theme === "dark" ? "dark" : "light";
        }
        if (typeof ctx.locale === "string") {
          document.documentElement.lang = ctx.locale;
        }
      },
      onDragOver(active) {
        if (dropOverlay) dropOverlay.hidden = !active;
      },
      onShellCommand(command) {
        if (command === "file.print") window.print();
        else if (command === "edit.find" && findBar) {
          findBar.hidden = false;
          findInput?.focus();
        } else if (command === "view.zoomIn") stepZoom(0.25);
        else if (command === "view.zoomOut") stepZoom(-0.25);
        else if (command === "view.zoomReset") setZoomMode("1");
        return { ok: true, command };
      },
      onHostFontsChanged(loaded) {
        setStatus(`Synced host fonts (${loaded.join(", ")})`);
        void refreshAll();
      },
      onDocumentChanged(_reason, state) {
        if (state && typeof state.fileName === "string") {
          currentFileName = state.fileName;
        }
        void refreshAll(true);
      },
    });
    installWindowEmbedHandshake(embedBridge);

    globalThis.__pgx2Studio = {
      wasm: wasmMod,
      session,
      bridge: embedBridge,
      HostFontsBridge,
      syncHostFonts: (families) => embedBridge.syncHostFonts(families),
      refresh: () => refreshAll(true),
    };

    bindImeAndKeyboard();
    bindToolbarAndInspector();
    await refreshAll(true);
    if (bundledCount > 0) {
      setStatus(`Ready · ${bundledCount} bundled OFL font faces loaded`);
    }
  } catch (err) {
    showError(err);
  }
}

void boot();
