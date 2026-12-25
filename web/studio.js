import {
  loadPgx2Wasm,
  blitRgbaToCanvas2D,
  renderPgxwToCanvas2D,
  WebGpuPageRenderer,
  Pgx2EmbedBridge,
  HostFontsBridge,
  installWindowEmbedHandshake,
} from "./src/index.js";

const canvas = /** @type {HTMLCanvasElement} */ (document.getElementById("page-canvas"));
const statusEl = document.getElementById("status");
const pageLabel = document.getElementById("page-label");
const modeSelect = /** @type {HTMLSelectElement} */ (document.getElementById("render-mode"));
const fileInput = /** @type {HTMLInputElement} */ (document.getElementById("file-input"));
const editInput = /** @type {HTMLTextAreaElement} */ (document.getElementById("edit-input"));
const toolbar = document.getElementById("toolbar");

let session = null;
let gpuRenderer = null;
let embedBridge = null;
let currentPage = 0;

function setStatus(text) {
  if (statusEl) statusEl.textContent = text;
}

function renderCurrentPage() {
  if (!session) return;
  const total = Math.max(1, session.pageCount());
  currentPage = Math.max(0, Math.min(total - 1, currentPage));
  if (pageLabel) pageLabel.textContent = `Page ${currentPage + 1} / ${total}`;
  const t0 = performance.now();
  const mode = modeSelect ? modeSelect.value : "rgba8";
  if (mode === "pgxw") {
    const pgxw = session.renderPgxw(currentPage, 96);
    renderPgxwToCanvas2D(canvas, pgxw);
    setStatus(`PGXW rendered (${pgxw.byteLength} B) in ${(performance.now() - t0).toFixed(1)} ms`);
  } else if (mode === "webgpu" && gpuRenderer) {
    const frame = session.renderPageRgbaZeroCopy(currentPage, 96);
    const used = gpuRenderer.present(frame);
    setStatus(
      `${used.toUpperCase()} ${frame.width}x${frame.height} in ${(performance.now() - t0).toFixed(1)} ms`
    );
  } else {
    const frame = session.renderPageRgbaZeroCopy(currentPage, 96);
    blitRgbaToCanvas2D(canvas, frame);
    setStatus(`RGBA8 ${frame.width}x${frame.height} in ${(performance.now() - t0).toFixed(1)} ms`);
  }
}

function downloadBlob(bytes, mime, filename) {
  const url = URL.createObjectURL(new Blob([bytes], { type: mime }));
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  a.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

async function boot() {
  try {
    const mod = await loadPgx2Wasm("./dist/pgx2_wasm.wasm");
    session = mod.createSession();
    session.createBlank();

    gpuRenderer = new WebGpuPageRenderer(canvas);
    await gpuRenderer.init();

    embedBridge = new Pgx2EmbedBridge({
      runtime: session,
      onChromeSet(chrome) {
        if (toolbar) toolbar.hidden = chrome.toolbar === false;
      },
      onHostFontsChanged(loaded) {
        setStatus(`Synced host fonts (${loaded.join(", ")})`);
        renderCurrentPage();
      },
    });
    installWindowEmbedHandshake(embedBridge, { allowOpaqueOrigin: true });

    // Expose HostFontsBridge sync hook for embedded ConsorsOffice shells.
    globalThis.__pgx2Studio = {
      session,
      bridge: embedBridge,
      HostFontsBridge,
      syncHostFonts: (families) => embedBridge.syncHostFonts(families),
    };

    window.addEventListener("keydown", (ev) => {
      if (!(ev.metaKey || ev.ctrlKey)) return;
      const key = ev.key.toLowerCase();
      if (key === "s" || key === "o" || key === "p") {
        ev.preventDefault();
        embedBridge?.emitShellShortcut(`Mod+${key.toUpperCase()}`);
      }
    });

    renderCurrentPage();

    fileInput?.addEventListener("change", async () => {
      const f = fileInput.files && fileInput.files[0];
      if (!f || !session) return;
      const bytes = new Uint8Array(await f.arrayBuffer());
      session.openBytes(bytes);
      currentPage = 0;
      renderCurrentPage();
    });

    document.getElementById("btn-blank")?.addEventListener("click", () => {
      session.createBlank();
      currentPage = 0;
      renderCurrentPage();
    });

    document.getElementById("btn-insert")?.addEventListener("click", () => {
      const txt = editInput?.value || "";
      if (!txt) return;
      session.replaceUtf16(0, 0, txt + "\n");
      if (editInput) editInput.value = "";
      embedBridge?.emitDocumentChanged("studio.insert");
      renderCurrentPage();
    });

    document.getElementById("btn-undo")?.addEventListener("click", () => {
      session.undo();
      embedBridge?.emitDocumentChanged("studio.undo");
      renderCurrentPage();
    });

    document.getElementById("btn-redo")?.addEventListener("click", () => {
      session.redo();
      embedBridge?.emitDocumentChanged("studio.redo");
      renderCurrentPage();
    });

    document.getElementById("btn-prev")?.addEventListener("click", () => {
      currentPage = Math.max(0, currentPage - 1);
      renderCurrentPage();
    });

    document.getElementById("btn-next")?.addEventListener("click", () => {
      currentPage += 1;
      renderCurrentPage();
    });

    modeSelect?.addEventListener("change", renderCurrentPage);

    document.getElementById("btn-export-pdf")?.addEventListener("click", () => {
      downloadBlob(session.exportPdf(), "application/pdf", "document.pdf");
    });

    document.getElementById("btn-export-pages")?.addEventListener("click", () => {
      downloadBlob(session.exportPages(), "application/vnd.apple.pages", "document.pages");
    });
  } catch (err) {
    setStatus(`Boot error: ${err instanceof Error ? err.message : String(err)}`);
  }
}

void boot();
