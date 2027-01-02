/**
 * Framework-agnostic Web Component (`<pgx2-viewer>`) for pgx2-wasm.
 */
import { loadPgx2Wasm } from "../pgx2-wasm.js";
import { blitRgbaToCanvas2D } from "../renderer.js";

const BaseElement = typeof globalThis.HTMLElement === "function" ? globalThis.HTMLElement : class {};

export class Pgx2ViewerElement extends BaseElement {
  static get observedAttributes() {
    return ["page-index", "dpi"];
  }

  constructor() {
    super();
    this._session = null;
    this._dpi = 96;
    this._pageIndex = 0;
    this._resizeObserver = null;
    if (typeof this.attachShadow === "function") {
      const root = this.attachShadow({ mode: "open" });
      this._canvas = document.createElement("canvas");
      this._canvas.setAttribute("part", "canvas");
      this._canvas.style.display = "block";
      this._canvas.style.maxWidth = "100%";
      this._canvas.style.height = "auto";
      root.appendChild(this._canvas);
    } else {
      this._canvas = null;
    }
  }

  get dpi() {
    return this._dpi;
  }

  set dpi(value) {
    const num = Math.max(36, Math.min(600, Math.round(Number(value) || 96)));
    if (num !== this._dpi) {
      this._dpi = num;
      if (this._session) this.renderPage(this._pageIndex, this._dpi);
    }
  }

  get pageIndex() {
    return this._pageIndex;
  }

  set pageIndex(value) {
    const idx = Math.max(0, Math.floor(Number(value) || 0));
    if (idx !== this._pageIndex) {
      this._pageIndex = idx;
      if (this._session) this.renderPage(this._pageIndex, this._dpi);
    }
  }

  connectedCallback() {
    if (typeof globalThis.ResizeObserver === "function" && !this._resizeObserver) {
      this._resizeObserver = new globalThis.ResizeObserver(() => {
        if (this._session) this.renderPage(this._pageIndex, this._dpi);
      });
      this._resizeObserver.observe(this);
    }
  }

  attributeChangedCallback(name, _oldValue, newValue) {
    if (name === "dpi" && newValue !== null) {
      this.dpi = Number(newValue);
    } else if (name === "page-index" && newValue !== null) {
      this.pageIndex = Number(newValue);
    }
  }

  async init(wasmSource) {
    const mod = await loadPgx2Wasm(wasmSource);
    this._session = mod.createSession();
    this._session.createBlank();
    return this._session;
  }

  loadBytes(bytes) {
    if (!this._session) throw new Error("pgx2-viewer not initialized; call init() first");
    const info = this._session.openBytes(bytes);
    this._pageIndex = 0;
    this.renderPage(0);
    return info;
  }

  renderPage(pageIndex = this._pageIndex, dpi = this._dpi) {
    if (!this._session) return;
    this._pageIndex = Math.max(0, Math.floor(pageIndex));
    const parsedDpi = Number(dpi);
    this._dpi = Number.isFinite(parsedDpi) ? Math.max(36, Math.min(600, parsedDpi)) : 96;
    const dpr = typeof globalThis.devicePixelRatio === "number" ? Math.max(1, Math.min(3, globalThis.devicePixelRatio)) : 1;
    const renderDpi = Math.max(36, Math.min(600, this._dpi * dpr));
    const frame =
      typeof this._session.renderPageRgbaExactDpiZeroCopy === "function"
        ? this._session.renderPageRgbaExactDpiZeroCopy(this._pageIndex, renderDpi)
        : this._session.renderPageRgbaZeroCopy(this._pageIndex, Math.round(renderDpi));
    if (this._canvas) {
      blitRgbaToCanvas2D(this._canvas, frame);
      this._canvas.style.width = `${frame.width / dpr}px`;
      this._canvas.style.height = `${frame.height / dpr}px`;
    }
    return frame;
  }

  disconnectedCallback() {
    if (this._resizeObserver) {
      this._resizeObserver.disconnect();
      this._resizeObserver = null;
    }
    if (this._session) {
      this._session.free();
      this._session = null;
    }
  }
}

export function definePgx2ViewerElement(tagName = "pgx2-viewer") {
  if (typeof globalThis.customElements !== "undefined" && !globalThis.customElements.get(tagName)) {
    globalThis.customElements.define(tagName, Pgx2ViewerElement);
  }
  return Pgx2ViewerElement;
}
