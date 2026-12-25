/**
 * Framework-agnostic Web Component (`<pgx2-viewer>`) for @consorsoffice/pgx2-wasm.
 */
import { loadPgx2Wasm } from "../pgx2-wasm.js";
import { blitRgbaToCanvas2D } from "../renderer.js";

const BaseElement = typeof globalThis.HTMLElement === "function" ? globalThis.HTMLElement : class {};

export class Pgx2ViewerElement extends BaseElement {
  constructor() {
    super();
    this._session = null;
    this._dpi = 96;
    this._pageIndex = 0;
    if (typeof this.attachShadow === "function") {
      const root = this.attachShadow({ mode: "open" });
      this._canvas = document.createElement("canvas");
      this._canvas.setAttribute("part", "canvas");
      root.appendChild(this._canvas);
    } else {
      this._canvas = null;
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
    this._pageIndex = pageIndex;
    this._dpi = dpi;
    const frame = this._session.renderPageRgbaZeroCopy(pageIndex, dpi);
    if (this._canvas) {
      blitRgbaToCanvas2D(this._canvas, frame);
    }
    return frame;
  }

  disconnectedCallback() {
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
