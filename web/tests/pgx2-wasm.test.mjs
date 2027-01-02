import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import zlib from "node:zlib";

import {
  PGX2_MAX_FILE_BYTES,
  PGX2_RENDER_MODE,
  PGX2_WEBGPU_WGSL,
  PGX2_WEBGPU_OPAQUE_WGSL,
  loadPgx2Wasm,
  computeExactRenderDpi,
  getSrgbCanvas2DContext,
  isPixelAccurateRenderMode,
  blitRgbaToCanvas2D,
  decodePgxwStream,
  renderPgxwToCanvas2D,
  swapCanvasElement,
  WebGpuPageRenderer,
  isUsableParentOrigin,
  Pgx2EmbedBridge,
} from "../src/index.js";
import { createPgx2ReactAdapter } from "../src/adapters/react.js";
import { createPgx2VueAdapter } from "../src/adapters/vue.js";
import { Pgx2ViewerElement } from "../src/adapters/web-component.js";
import { verifyProvenance } from "../verify-provenance.mjs";
import { createDevServer } from "../dev-server.mjs";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const webDir = path.resolve(__dirname, "..");
const repoDir = path.resolve(webDir, "..");

/** Minimal stdlib PNG decoder returning { width, height, rgba } for 0-LSB parity check. */
function decodePngRgba(buf) {
  assert.equal(buf.subarray(0, 8).toString("hex"), "89504e470d0a1a0a", "valid PNG signature");
  let pos = 8;
  let width = 0;
  let height = 0;
  let colorType = 0;
  const idat = [];
  while (pos + 8 <= buf.length) {
    const len = buf.readUInt32BE(pos);
    const type = buf.subarray(pos + 4, pos + 8).toString("ascii");
    const chunk = buf.subarray(pos + 8, pos + 8 + len);
    pos += 12 + len;
    if (type === "IHDR") {
      width = chunk.readUInt32BE(0);
      height = chunk.readUInt32BE(4);
      colorType = chunk[9];
    } else if (type === "IDAT") {
      idat.push(chunk);
    } else if (type === "IEND") {
      break;
    }
  }
  const bpp = colorType === 6 ? 4 : colorType === 2 ? 3 : 0;
  assert.ok(bpp > 0, `supported PNG colorType=${colorType}`);
  const raw = zlib.inflateSync(Buffer.concat(idat));
  const stride = width * bpp;
  const recon = new Uint8Array(height * stride);
  const paeth = (a, b, c) => {
    const p = a + b - c;
    const pa = Math.abs(p - a);
    const pb = Math.abs(p - b);
    const pc = Math.abs(p - c);
    return pa <= pb && pa <= pc ? a : pb <= pc ? b : c;
  };
  let ip = 0;
  for (let y = 0; y < height; y += 1) {
    const flt = raw[ip++];
    const row = y * stride;
    const prev = (y - 1) * stride;
    for (let x = 0; x < stride; x += 1) {
      const r = raw[ip++];
      const left = x >= bpp ? recon[row + x - bpp] : 0;
      const up = y > 0 ? recon[prev + x] : 0;
      const ul = y > 0 && x >= bpp ? recon[prev + x - bpp] : 0;
      let v = r;
      if (flt === 1) v = (r + left) & 0xff;
      else if (flt === 2) v = (r + up) & 0xff;
      else if (flt === 3) v = (r + ((left + up) >> 1)) & 0xff;
      else if (flt === 4) v = (r + paeth(left, up, ul)) & 0xff;
      recon[row + x] = v;
    }
  }
  if (bpp === 4) return { width, height, rgba: recon };
  const rgba = new Uint8Array(width * height * 4);
  for (let i = 0; i < width * height; i += 1) {
    rgba[i * 4] = recon[i * 3];
    rgba[i * 4 + 1] = recon[i * 3 + 1];
    rgba[i * 4 + 2] = recon[i * 3 + 2];
    rgba[i * 4 + 3] = 255;
  }
  return { width, height, rgba };
}

test("1. PROVENANCE.json fail-closed verification passes and rejects tampering", () => {
  const webPkg = JSON.parse(fs.readFileSync(path.join(webDir, "package.json"), "utf8"));
  assert.equal(webPkg.private, true, "web/package.json must stay private");
  assert.equal(webPkg.publishConfig, undefined, "web/package.json must not define publishConfig");

  const res = verifyProvenance(webDir);
  assert.equal(res.ok, true);
  assert.ok(res.count >= 15);

  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "pgx2-prov-"));
  try {
    const prov = JSON.parse(fs.readFileSync(path.join(webDir, "PROVENANCE.json"), "utf8"));
    prov.artifacts[0].sha256 = "0".repeat(64);
    fs.mkdirSync(path.join(tmp, "dist"), { recursive: true });
    fs.copyFileSync(path.join(webDir, "dist/pgx2_wasm.wasm"), path.join(tmp, "dist/pgx2_wasm.wasm"));
    fs.writeFileSync(path.join(tmp, "PROVENANCE.json"), JSON.stringify(prov));
    assert.throws(() => verifyProvenance(tmp), /PROVENANCE_SHA256_MISMATCH/);
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});

test("2. WASM cdylib init, multi-session open/edit/undo/redo/PGXW/exports on real .pages corpus", async () => {
  const mod = await loadPgx2Wasm();
  const samplePath = path.join(repoDir, "fixtures/samples/sample-content.pages");
  const sampleBytes = new Uint8Array(fs.readFileSync(samplePath));
  assert.equal(mod.verifyBytes(sampleBytes), true);
  assert.equal(mod.verifyBytes(new Uint8Array([1, 2, 3, 4])), false);

  const s1 = mod.createSession();
  const s2 = mod.createSession();
  try {
    const info = s1.openBytes(sampleBytes);
    assert.ok(info.pageCount >= 1);

    const frame = s1.renderPageRgbaZeroCopy(0, 96);
    assert.ok(frame.width > 500 && frame.height > 700);
    assert.equal(frame.byteLength, frame.width * frame.height * 4);
    assert.equal(frame.rgba.buffer, mod.memory.buffer, "zero-copy view over WebAssembly.Memory");

    const pgxw = s1.renderPgxw(0, 96);
    const decoded = decodePgxwStream(pgxw);
    assert.equal(decoded.version, 1);
    assert.ok(decoded.commands.length >= 3);
    assert.equal(decoded.commands[0].kind, "BeginFrame");
    assert.equal(decoded.commands[decoded.commands.length - 1].kind, "EndFrameChecksum64");

    const stateBefore = s1.getState();
    s1.replaceUtf16(0, 0, "Host Shell WASM Edit\n");
    const stateEdited = s1.getState();
    assert.equal(stateEdited.canUndo, true);
    assert.ok(stateEdited.charCount > stateBefore.charCount);

    s1.undo();
    assert.equal(s1.getState().charCount, stateBefore.charCount);
    s1.redo();
    assert.equal(s1.getState().charCount, stateEdited.charCount);

    const pdf = s1.exportPdf();
    assert.equal(Buffer.from(pdf.subarray(0, 5)).toString("ascii"), "%PDF-");
    const savedPages = s1.exportPages();
    assert.equal(mod.verifyBytes(savedPages), true);
    const docx = s1.exportDocx();
    assert.equal(docx[0], 0x50);
    assert.equal(docx[1], 0x4b);
    const html = Buffer.from(s1.exportHtml()).toString("utf8");
    assert.ok(html.includes("<html") || html.includes("<!DOCTYPE html"));

    // Independent second session works on blank document simultaneously.
    s2.createBlank();
    assert.equal(s2.pageCount(), 1);
  } finally {
    s1.free();
    s2.free();
  }
});

test("3. Host office shell MessagePort RPC contract + host-fonts-v1 + 64 MiB guard", async () => {
  const mod = await loadPgx2Wasm();
  const session = mod.createSession();
  let lastChrome = null;
  let lastShellCtx = null;
  let lastDrag = false;

  const bridge = new Pgx2EmbedBridge({
    runtime: session,
    onChromeSet(c) {
      lastChrome = c;
    },
    onShellContext(ctx) {
      lastShellCtx = ctx;
    },
    onDragOver(a) {
      lastDrag = a;
    },
    onShellCommand(cmd) {
      return `executed:${cmd}`;
    },
  });

  const { port1: hostPort, port2: guestPort } = new MessageChannel();
  const receivedEvents = [];
  const pending = new Map();
  let nextReq = 1;

  hostPort.onmessage = (ev) => {
    const msg = ev.data;
    if (msg?.type === "pgx2-event") {
      receivedEvents.push(msg);
    } else if (msg?.type === "pgx2-response") {
      const p = pending.get(msg.id);
      if (p) {
        pending.delete(msg.id);
        p.resolve(msg);
      }
    }
  };
  hostPort.start();

  const callRpc = (method, params = {}, transfer = []) => {
    const id = `req-${nextReq++}`;
    return new Promise((resolve) => {
      pending.set(id, { resolve });
      hostPort.postMessage({ type: "pgx2-request", id, method, params }, transfer);
    });
  };

  try {
    bridge.attachPort(guestPort, "sess-consor-1");
    const readyRes = await callRpc("ready");
    assert.equal(readyRes.ok, true);
    assert.ok(readyRes.result.capabilities.includes("host-fonts-v1"));
    assert.ok(readyRes.result.capabilities.includes("transferable-array-buffer"));

    const sampleBytes = fs.readFileSync(path.join(repoDir, "fixtures/samples/sample-content.pages"));
    const transferBuf = sampleBytes.buffer.slice(
      sampleBytes.byteOffset,
      sampleBytes.byteOffset + sampleBytes.byteLength
    );
    const loadRes = await callRpc(
      "loadFile",
      { bytes: transferBuf, fileName: "sample-content.pages" },
      [transferBuf]
    );
    assert.equal(loadRes.ok, true);
    assert.equal(loadRes.result.dirty, false);
    assert.ok(loadRes.result.pageCount >= 1);

    // Reject oversized >64 MiB payload fail-closed.
    const oversized = new Uint8Array(PGX2_MAX_FILE_BYTES + 1);
    const badRes = await callRpc("loadFile", { bytes: oversized });
    assert.equal(badRes.ok, false);
    assert.equal(badRes.error.code, "PGX2_FILE_TOO_LARGE");

    const autoRes = await callRpc("automation.execute", {
      action: "replaceUtf16",
      start: 0,
      end: 0,
      text: "RPC ",
    });
    assert.equal(autoRes.ok, true);
    assert.equal(autoRes.result.state.dirty, true);

    const savedRes = await callRpc("notifySaved", { fileName: "saved.pages" });
    assert.equal(savedRes.ok, true);
    assert.equal(savedRes.result.dirty, false);

    const printRes = await callRpc("getPrintPages", { dpi: 72 });
    assert.equal(printRes.ok, true);
    assert.ok(printRes.result.pages.length >= 1);
    assert.ok(printRes.result.pages[0].rgba instanceof ArrayBuffer);

    const pdfRes = await callRpc("exportPdf");
    assert.equal(pdfRes.ok, true);
    assert.ok(pdfRes.result.bytes instanceof ArrayBuffer);

    const pagesRes = await callRpc("exportPages");
    assert.equal(pagesRes.ok, true);
    const verRes = await callRpc("verifyBytes", { bytes: pagesRes.result.bytes });
    assert.equal(verRes.result.valid, true);

    const docxRes = await callRpc("exportDocx");
    assert.equal(docxRes.ok, true);
    const htmlRes = await callRpc("exportHtml");
    assert.equal(htmlRes.ok, true);

    await callRpc("chrome.set", { toolbar: false });
    assert.equal(lastChrome.toolbar, false);
    await callRpc("setShellContext", { locale: "ko-KR", theme: "light" });
    assert.equal(lastShellCtx.locale, "ko-KR");
    await callRpc("setDragOver", { active: true });
    assert.equal(lastDrag, true);

    const caretBefore = await callRpc("getCaretRect", { utf16Offset: 0, dpi: 96 });
    assert.equal(caretBefore.ok, true);
    const caretAfter = await callRpc("getCaretRect", { utf16Offset: 4, dpi: 96 });
    assert.equal(caretAfter.ok, true);
    assert.ok(
      caretAfter.result.x > caretBefore.result.x,
      `real layout getCaretRect must advance x (${caretAfter.result.x} > ${caretBefore.result.x})`
    );

    const paraRes = await callRpc("readParagraphRange", { start: 0, count: 10 });
    assert.equal(paraRes.ok, true);
    assert.ok(paraRes.result.totalParagraphs >= 1);
    assert.ok(paraRes.result.paragraphs.length >= 1);

    const copilotRes = await callRpc("applyCopilotEdits", {
      edits: [{ paragraphIndex: 0, text: "Copilot Rewritten Heading" }],
    });
    assert.equal(copilotRes.ok, true);
    assert.equal(copilotRes.result.applied, 1);
    const paraAfter = await callRpc("readParagraphRange", { start: 0, count: 1 });
    assert.equal(paraAfter.result.paragraphs[0].text, "Copilot Rewritten Heading");

    assert.equal(isUsableParentOrigin("https://app.host.local"), true);
    assert.equal(isUsableParentOrigin("tauri://localhost"), true);
    assert.equal(isUsableParentOrigin("null"), false);
    assert.equal(isUsableParentOrigin("javascript:alert(1)"), false);

    // Ensure studio.js enforces strict parent origin validation without allowOpaqueOrigin bypass.
    const studioSrc = fs.readFileSync(path.join(webDir, "studio.js"), "utf8");
    assert.ok(
      !studioSrc.includes("allowOpaqueOrigin"),
      "studio.js must not bypass isUsableParentOrigin with allowOpaqueOrigin"
    );

    const scRes = await callRpc("shell_shortcut", { shortcut: "Mod+S" });
    assert.equal(scRes.ok, true);
    const cmdRes = await callRpc("shell_command", { command: "file.print" });
    assert.equal(cmdRes.result.output, "executed:file.print");

    // Genuine integrated host-fonts-v1 canonical wire schema ({ schemaVersion: 1, reason: 'shell_fonts', requestId, op, list, data })
    // plus backward-compatible fallback on the SAME Pgx2EmbedBridge MessagePort!
    const fontCand = [
      path.join(repoDir, "assets/fonts/Carlito-Regular.ttf"),
      "/System/Library/Fonts/Supplemental/Arial.ttf",
      "/System/Library/Fonts/HelveticaNeue.ttc",
      "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
    ].find((p) => fs.existsSync(p));
    assert.ok(fontCand, "expected bundled Carlito or system TTF/TTC font for host-fonts-v1 test");
    const fontBytes = fs.readFileSync(fontCand);

    const origOnMsg = hostPort.onmessage;
    hostPort.onmessage = (ev) => {
      const msg = ev.data;
      if (msg?.reason === "shell_fonts") {
        assert.equal(msg.schemaVersion, 1, "host-fonts-v1 request must carry schemaVersion: 1");
        if (msg.op === "list") {
          void callRpc("hostFontsReply", {
            schemaVersion: 1,
            requestId: msg.requestId,
            op: "list",
            ok: true,
            list: [{ family: "Helvetica Neue", faceIndex: 0 }],
          });
        } else if (msg.op === "read") {
          const ab = fontBytes.buffer.slice(
            fontBytes.byteOffset,
            fontBytes.byteOffset + fontBytes.byteLength
          );
          hostPort.postMessage(
            {
              schemaVersion: 1,
              reason: "shell_fonts",
              requestId: msg.requestId,
              op: "read",
              ok: true,
              family: msg.face,
              faceIndex: 0,
              data: ab,
            },
            [ab]
          );
        }
        return;
      }
      origOnMsg(ev);
    };

    const hfEnable = await callRpc("enableHostFonts", { enabled: true, sync: true });
    assert.equal(hfEnable.ok, true);
    assert.equal(hfEnable.result.enabled, true);
    assert.deepEqual(hfEnable.result.synced, ["Helvetica Neue"]);
    assert.equal(bridge.isHostFontsEnabled(), true);

    // Also verify backward compatibility with legacy { faces, bytes } response payload.
    const legacyResp = await new Promise((resolve, reject) => {
      const { port1: p1, port2: p2 } = new MessageChannel();
      const hb = new (bridge.getHostFontsBridge().constructor)(p1);
      p1.onmessage = (ev) => hb.handleHostMessage(ev.data);
      p1.start();
      p2.onmessage = (ev) => {
        const req = ev.data;
        if (req.op === "list") {
          p2.postMessage({
            reason: "shell_fonts",
            requestId: req.requestId,
            ok: true,
            faces: [{ family: "LegacySans", faceIndex: 0 }],
          });
        } else if (req.op === "read") {
          const ab = fontBytes.buffer.slice(
            fontBytes.byteOffset,
            fontBytes.byteOffset + fontBytes.byteLength
          );
          p2.postMessage(
            {
              reason: "shell_fonts",
              requestId: req.requestId,
              ok: true,
              family: "LegacySans",
              faceIndex: 0,
              bytes: ab,
            },
            [ab]
          );
        }
      };
      p2.start();
      hb.listFonts()
        .then(async (list) => {
          const read = await hb.readFontBytes(list[0].family, 0);
          p1.close();
          p2.close();
          resolve({ list, len: read.bytes.byteLength });
        })
        .catch((err) => {
          p1.close();
          p2.close();
          reject(err);
        });
    });
    assert.equal(legacyResp.list[0].family, "LegacySans");
    assert.equal(legacyResp.len, fontBytes.byteLength);

    const blankRes = await callRpc("createBlankDocument");
    assert.equal(blankRes.ok, true);
    assert.ok(receivedEvents.some((e) => e.event === "ready"));
    assert.ok(receivedEvents.some((e) => e.event === "document-changed"));
    assert.ok(receivedEvents.some((e) => e.event === "shell_shortcut"));
  } finally {
    hostPort.close();
    guestPort.close();
    session.free();
  }
});

test("4. 100.000% 0-LSB Native CLI PNG == Browser WASM RGBA8 pixel parity", async () => {
  const cargoTargetDir = JSON.parse(
    execFileSync("cargo", ["metadata", "--format-version", "1", "--no-deps"], {
      cwd: repoDir,
      encoding: "utf8",
    })
  ).target_directory;
  const cliPath = path.join(cargoTargetDir, "release", "pgx2-cli");
  if (!fs.existsSync(cliPath)) {
    throw new Error(`Release pgx2-cli missing at ${cliPath}; run cargo build --release -p pgx2-cli`);
  }
  const samplePath = path.join(repoDir, "fixtures/samples/sample-content.pages");
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "pgx2-parity-"));
  try {
    // Use identical empty font dir (deterministic procedural glyphs) OR identical font bytes so both
    // native CLI and WASM share 100% identical font inputs.
    const emptyFontDir = path.join(tmpDir, "empty-fonts");
    fs.mkdirSync(emptyFontDir, { recursive: true });
    const nativePngPath = path.join(tmpDir, "native.png");

    // Prefer bundled OFL Carlito font so native CLI and WASM share 100% identical TrueType outlines across all OSes.
    const ttfCand = [
      path.join(repoDir, "assets/fonts/Carlito-Regular.ttf"),
      "/System/Library/Fonts/Supplemental/Arial.ttf",
      "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
      "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ].find((p) => fs.existsSync(p));

    const mod = await loadPgx2Wasm();
    const session = mod.createSession();
    try {
      const cliArgs = ["render-png", samplePath, nativePngPath, "--dpi", "96", "--no-system-fonts"];
      if (ttfCand) {
        const ttfBytes = new Uint8Array(fs.readFileSync(ttfCand));
        session.registerFontBytes("Helvetica Neue", ttfBytes, 0);
        session.registerFontBytes("HelveticaNeue", ttfBytes, 0);
        cliArgs.push("--font", ttfCand);
      }

      execFileSync(cliPath, cliArgs, {
        cwd: repoDir,
        env: { ...process.env, PGX2_FONT_DIR: emptyFontDir },
      });

      const nativePng = decodePngRgba(fs.readFileSync(nativePngPath));
      const sampleBytes = new Uint8Array(fs.readFileSync(samplePath));
      session.openBytes(sampleBytes);
      const wasmFrame = session.renderPageRgbaZeroCopy(0, 96);

      assert.equal(wasmFrame.width, nativePng.width, "identical width");
      assert.equal(wasmFrame.height, nativePng.height, "identical height");
      assert.equal(wasmFrame.rgba.length, nativePng.rgba.length, "identical RGBA byte length");

      let mismatches = 0;
      for (let i = 0; i < wasmFrame.rgba.length; i += 1) {
        if (wasmFrame.rgba[i] !== nativePng.rgba[i]) {
          mismatches += 1;
        }
      }
      assert.equal(
        mismatches,
        0,
        `100.000% 0-LSB Native CLI PNG == WASM RGBA8 parity violated (${mismatches} differing bytes)`
      );
    } finally {
      session.free();
    }
  } finally {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }
});

test("5. CSP-safe dev-server (--check), WebGPU renderer fallback, & React/Vue/WebComponent adapters", async () => {
  assert.equal(typeof createPgx2ReactAdapter, "function");
  assert.equal(typeof createPgx2VueAdapter, "function");
  assert.equal(typeof Pgx2ViewerElement, "function");
  assert.ok(PGX2_WEBGPU_WGSL.includes("@fragment"));
  assert.ok(PGX2_WEBGPU_WGSL.includes("textureSample"));

  const fakeCanvas = {
    width: 0,
    height: 0,
    getContext() {
      return {
        putImageData() {},
      };
    },
  };
  const gpu = new WebGpuPageRenderer(/** @type {any} */ (fakeCanvas));
  const backend = await gpu.init();
  assert.equal(backend, "canvas2d");

  const srv = createDevServer(webDir);
  await new Promise((resolve) => srv.listen(0, "127.0.0.1", resolve));
  try {
    const addr = srv.address();
    const port = typeof addr === "object" && addr ? addr.port : 0;
    const res = await fetch(`http://127.0.0.1:${port}/`);
    assert.equal(res.status, 200);
    const csp = res.headers.get("content-security-policy") || "";
    assert.ok(!csp.includes("'unsafe-eval'"), "CSP must forbid 'unsafe-eval'");
    assert.ok(csp.includes("default-src 'self'"), "CSP must lock default-src to self");
    const html = await res.text();
    assert.ok(!html.includes("https://"), "index.html must contain 0 external CDN URLs");
  } finally {
    await new Promise((resolve) => srv.close(resolve));
  }
});

test("6. WASM createSample() produces rich multi-feature .pages archive and renders cleanly", async () => {
  const mod = await loadPgx2Wasm();
  const session = mod.createSample();
  try {
    assert.ok(session.pageCount() >= 1);
    const frame = session.renderPageRgbaZeroCopy(0, 96);
    assert.ok(frame.width > 500 && frame.height > 700);
    const saved = session.exportPages();
    assert.equal(mod.verifyBytes(saved), true);
    const pdf = session.exportPdf();
    assert.equal(Buffer.from(pdf.subarray(0, 5)).toString("ascii"), "%PDF-");
  } finally {
    session.free();
  }
});

test("7. Exact HiDPI rendering, pages layout, hit-testing, selection rects, IME, find & inspector mutations", async () => {
  const mod = await loadPgx2Wasm();
  const session = mod.createSample();
  try {
    const f96 = session.renderPageRgba(0, 96);
    const f192 = session.renderPageRgba(0, 192);
    assert.ok(
      Math.abs(f192.width - f96.width * 2) <= 2,
      `192 DPI width (${f192.width}) must be ~2x 96 DPI width (${f96.width})`
    );
    assert.ok(
      Math.abs(f192.height - f96.height * 2) <= 2,
      `192 DPI height (${f192.height}) must be ~2x 96 DPI height (${f96.height})`
    );

    const layout = session.getPagesLayout();
    assert.ok(layout.pageCount >= 1);
    assert.equal(layout.pages.length, layout.pageCount);
    assert.ok(layout.pages[0].widthPt > 400);
    assert.ok(Array.isArray(layout.spreadSlots));

    const hit = session.hitTest(0, 80, 90);
    assert.equal(typeof hit.utf16Offset, "number");
    assert.equal(hit.pageIndex, 0);

    const sel = session.getSelectionRects(0, 10, 192);
    assert.equal(sel.startUtf16, 0);
    assert.equal(sel.endUtf16, 10);
    assert.ok(sel.rects.length >= 1);

    const c1 = session.setImeComposition(true, 0, 0, "하");
    assert.equal(c1, 1);
    const c2 = session.setImeComposition(false, 0, 1, "한글입력 ");
    assert.equal(c2, 5);
    assert.equal(session.readUtf16Range(0, 5), "한글입력 ");

    const found = session.findText("한글입력", false);
    assert.equal(found.total, 1);
    assert.equal(found.matches[0].startUtf16, 0);
    assert.equal(found.matches[0].endUtf16, 4);

    session.applyCharacterStyle({
      startUtf16: 0,
      endUtf16: 2,
      bold: true,
      italic: true,
      underline: true,
      colorHex: "#0969da",
    });
    const style = session.getSelectionStyle(0, 2);
    assert.equal(style.bold, true);
    assert.equal(style.italic, true);
    assert.equal(style.underline, true);

    session.setParagraphStyle({ utf16Offset: 0, alignment: "center", spaceAfterPt: 10 });
    session.setPageSetup({
      paperId: "na-letter",
      facingPages: true,
      headerText: "Studio Header",
      footerText: "Studio Footer",
    });
    session.mutateTableCell({ tableIndex: 0, row: 1, col: 0, text: "WasmTableCell" });
    assert.ok(session.insertFootnote(2, "WASM Footnote") > 0);
    assert.ok(session.insertHyperlink(0, 2, "https://example.org") > 0);
    assert.ok(session.insertToc("Table of Contents", 0) > 0);
    assert.equal(typeof session.resolveTrackedChanges(true), "number");

    const meta = session.getDocumentMetadata();
    assert.equal(meta.pageSetup.paperId, "na-letter");
    assert.equal(meta.facingPages, true);
    assert.ok(meta.counts.footnotes >= 1);

    const epub = session.exportEpub();
    assert.equal(epub[0], 0x50);
    assert.equal(epub[1], 0x4b);
    const md = session.exportMarkdown();
    assert.ok(md.length > 10);
    const png = session.exportPng(0, 96);
    assert.equal(Buffer.from(png.subarray(0, 8)).toString("hex"), "89504e470d0a1a0a");

    const imp = mod.createSession();
    try {
      assert.ok(imp.importEpub(epub).pageCount >= 1);
      assert.ok(imp.importHtml("<html><body><h1>Hi</h1><p>World</p></body></html>").pageCount >= 1);
      const docx = imp.exportDocx();
      assert.ok(imp.importDocx(docx).pageCount >= 1);
    } finally {
      imp.free();
    }

    // Verify PGXW Canvas2D replay handles rounded rects and SVG fragments without throwing.
    const pgxw = session.renderPgxw(0, 96);
    let drawCalls = 0;
    const mockCtx = {
      save() {},
      restore() {},
      translate() {},
      beginPath() {},
      rect() {},
      clip() {},
      roundRect() { drawCalls += 1; },
      fill() { drawCalls += 1; },
      fillRect() { drawCalls += 1; },
      strokeRect() { drawCalls += 1; },
      moveTo() {},
      lineTo() {},
      stroke() { drawCalls += 1; },
      fillText() { drawCalls += 1; },
      quadraticCurveTo() {},
      closePath() {},
    };
    const mockCanvas = { width: 0, height: 0, getContext: () => mockCtx };
    const cmdCount = renderPgxwToCanvas2D(/** @type {any} */ (mockCanvas), pgxw);
    assert.ok(cmdCount > 5);
    assert.ok(drawCalls > 5);
  } finally {
    session.free();
  }
});

test("8. Encrypted .iwpv2 inspect/save/open roundtrip, canvas swap, and embed onDocumentChanged callbacks", async () => {
  const mod = await loadPgx2Wasm();
  const s = mod.createSession();
  const changedReasons = [];
  const bridge = new Pgx2EmbedBridge({
    runtime: s,
    onDocumentChanged(reason) {
      changedReasons.push(reason);
    },
  });

  const { port1: hostPort, port2: guestPort } = new MessageChannel();
  const pending = new Map();
  let reqId = 1;
  hostPort.onmessage = (ev) => {
    if (ev.data?.type === "pgx2-response") {
      const p = pending.get(ev.data.id);
      if (p) {
        pending.delete(ev.data.id);
        p.resolve(ev.data);
      }
    }
  };
  hostPort.start();
  const callRpc = (method, params = {}, transfer = []) => {
    const id = `enc-${reqId++}`;
    return new Promise((resolve) => {
      pending.set(id, { resolve });
      hostPort.postMessage({ type: "pgx2-request", id, method, params }, transfer);
    });
  };

  try {
    bridge.attachPort(guestPort, "sess-enc-1");
    await callRpc("createBlankDocument", { fileName: "Secret.pages" });
    await callRpc("automation.execute", {
      action: "replaceUtf16",
      start: 0,
      end: 0,
      text: "Top Secret Payload",
    });
    await callRpc("applyCopilotEdits", {
      edits: [{ paragraphIndex: 0, text: "Top Secret Updated" }],
    });

    assert.ok(changedReasons.includes("createBlankDocument"));
    assert.ok(changedReasons.includes("automation.replaceUtf16"));
    assert.ok(changedReasons.includes("applyCopilotEdits"));

    const encBytes = s.saveEncryptedPages("pw-9876", "four digits");
    const inspRes = await callRpc("inspectFile", { bytes: encBytes });
    assert.equal(inspRes.ok, true);
    assert.equal(inspRes.result.encrypted, true);
    assert.equal(inspRes.result.passwordHint, "four digits");

    const wrongRes = await callRpc("openEncryptedFile", {
      bytes: encBytes,
      password: "wrong",
      fileName: "Secret.pages",
    });
    assert.equal(wrongRes.ok, false);

    const openRes = await callRpc("openEncryptedFile", {
      bytes: encBytes,
      password: "pw-9876",
      fileName: "Secret.pages",
    });
    assert.equal(openRes.ok, true);
    assert.ok(changedReasons.includes("openEncryptedFile"));
    assert.equal(s.readUtf16Range(0, 18), "Top Secret Updated");

    const findRes = await callRpc("findText", { query: "Secret", caseSensitive: true });
    assert.equal(findRes.ok, true);
    assert.equal(findRes.result.total, 1);

    const mdRes = await callRpc("exportMarkdown");
    assert.equal(mdRes.ok, true);
    assert.ok(mdRes.result.markdown.includes("Top Secret Updated"));

    const epubRes = await callRpc("exportEpub");
    assert.equal(epubRes.ok, true);
    assert.ok(epubRes.result.bytes instanceof ArrayBuffer);

    const pngRes = await callRpc("exportPng", { pageIndex: 0, dpi: 96 });
    assert.equal(pngRes.ok, true);
    assert.ok(pngRes.result.bytes instanceof ArrayBuffer);

    // Verify swapCanvasElement safely replaces a DOM canvas node.
    let replacedNode = null;
    const oldCanvas = {
      width: 600,
      height: 800,
      cloneNode() {
        return { width: 0, height: 0 };
      },
      parentNode: {
        replaceChild(next) {
          replacedNode = next;
        },
      },
    };
    const swapped = swapCanvasElement(/** @type {any} */ (oldCanvas));
    assert.equal(swapped, replacedNode);
    assert.equal(swapped.width, 600);
    assert.equal(swapped.height, 800);
  } finally {
    hostPort.close();
    guestPort.close();
    s.free();
  }
});

test("9. Security hardening: seedHostEntropy fails closed without CSPRNG and non-ASCII colors do not trap", async () => {
  const wasm = await loadPgx2Wasm();
  const s = wasm.createSession();
  try {
    s.createBlank();
    s.replaceUtf16(0, 0, "Hardening check");
    s.applyCharacterStyle({
      startUtf16: 0,
      endUtf16: 5,
      bold: true,
      colorHex: "#가나",
      backgroundHex: "#가나ab",
    });
    s.setPageSetup({ sectionBackgroundHex: "#가나" });

    assert.throws(() => wasm.seedHostEntropy(new Uint8Array(16)), /32-byte/);

    const origDesc = Object.getOwnPropertyDescriptor(globalThis, "crypto");
    Object.defineProperty(globalThis, "crypto", {
      value: undefined,
      configurable: true,
      writable: true,
    });
    try {
      assert.throws(() => wasm.seedHostEntropy(), /CSPRNG unavailable/);
      assert.throws(() => s.saveEncryptedPages("pw-test", "hint"), /CSPRNG unavailable/);
    } finally {
      if (origDesc) {
        Object.defineProperty(globalThis, "crypto", origDesc);
      }
    }
  } finally {
    s.free();
  }
});

test("10. Exact floating-point DPI WASM export, sRGB Canvas2D, WebGPU alpha parity, and Fail-Closed bounds", async () => {
  const mod = await loadPgx2Wasm();
  assert.equal(typeof mod.exports.pgx2_render_page_rgba_exact_dpi, "function");
  assert.equal(typeof mod.exports.render_page_scene_rgba_exact_dpi, "function");

  const session = mod.createSample();
  try {
    // 0-LSB identity between integer 96 DPI and exact floating-point 96.0 DPI.
    const int96 = session.renderPageRgba(0, 96);
    const exact96 = session.renderPageRgbaExactDpi(0, 96.0);
    assert.equal(exact96.width, int96.width);
    assert.equal(exact96.height, int96.height);
    assert.deepEqual(exact96.rgba, int96.rgba);

    // Exact fractional Retina DPI (e.g. zoom=1.15, dpr=1.5 => 165.6 DPI) produces exact physical dims.
    const layout = session.getPagesLayout();
    const page0 = layout.pages[0];
    const fracDpi = 96 * 1.15 * 1.5;
    const exactFrac = session.renderPageRgbaExactDpiZeroCopy(0, fracDpi);
    assert.equal(exactFrac.rgba.buffer, mod.memory.buffer, "zero-copy view over WebAssembly.Memory");
    const expectedW = Math.max(1, Math.round((page0.widthPt * fracDpi) / 72));
    const expectedH = Math.max(1, Math.round((page0.heightPt * fracDpi) / 72));
    assert.ok(
      Math.abs(exactFrac.width - expectedW) <= 1,
      `fractional DPI ${fracDpi} width ${exactFrac.width} expected ~${expectedW}`
    );
    assert.ok(
      Math.abs(exactFrac.height - expectedH) <= 1,
      `fractional DPI ${fracDpi} height ${exactFrac.height} expected ~${expectedH}`
    );
    const floorFrac = session.renderPageRgbaExactDpi(0, Math.floor(fracDpi));
    assert.ok(
      exactFrac.width > floorFrac.width,
      `fractional ${fracDpi}dpi width (${exactFrac.width}) must exceed integer ${Math.floor(fracDpi)}dpi width (${floorFrac.width})`
    );

    // Fail-Closed invalid/NaN/Inf/huge DPI bounds in BOTH JS wrapper and raw WASM C-ABI.
    for (const badDpi of [Number.NaN, Number.POSITIVE_INFINITY, Number.NEGATIVE_INFINITY, 0, -96, 0.5, 600.1, 10_000]) {
      assert.throws(() => session.renderPageRgbaExactDpiZeroCopy(0, badDpi), RangeError);
      assert.equal(mod.exports.pgx2_render_page_rgba_exact_dpi(session.handle, 0, badDpi), -2);
      assert.equal(mod.exports.render_page_scene_rgba_exact_dpi(session.handle, 0, badDpi), -2);
      assert.ok(session.lastError().length > 0, `expected non-empty error for badDpi=${badDpi}`);
    }
    // A4 at 600 DPI exceeds the 64 MiB WASM framebuffer transfer cap -> Fail-Closed.
    assert.throws(() => session.renderPageRgbaExactDpiZeroCopy(0, 600.0), /transfer cap|budget|failed/);

    // Canvas2D explicit { colorSpace: "srgb" } + safe fallback for minimal mocks.
    const ctxCalls = [];
    const putCalls = [];
    const origImageData = globalThis.ImageData;
    let lastImageDataOpts = null;
    class MockImageData {
      constructor(data, width, height, opts) {
        this.data = data;
        this.width = width;
        this.height = height;
        lastImageDataOpts = opts || null;
      }
    }
    globalThis.ImageData = /** @type {any} */ (MockImageData);
    try {
      const srgbCanvas = {
        width: 0,
        height: 0,
        getContext(kind, opts) {
          ctxCalls.push({ kind, opts });
          return {
            putImageData(img, x, y) {
              putCalls.push({ img, x, y });
            },
          };
        },
      };
      blitRgbaToCanvas2D(/** @type {any} */ (srgbCanvas), {
        width: 2,
        height: 2,
        rgba: new Uint8ClampedArray(16).fill(255),
      });
      assert.equal(ctxCalls.length, 1);
      assert.equal(ctxCalls[0].kind, "2d");
      assert.deepEqual(ctxCalls[0].opts, { colorSpace: "srgb" });
      assert.deepEqual(lastImageDataOpts, { colorSpace: "srgb" });
      assert.equal(putCalls.length, 1);

      // Minimal mock that rejects options object falls back safely to getContext("2d").
      let fallbackCalls = 0;
      const legacyCanvas = {
        getContext(kind, opts) {
          fallbackCalls += 1;
          if (opts !== undefined) {
            throw new TypeError("options unsupported");
          }
          return { kind };
        },
      };
      const fbCtx = getSrgbCanvas2DContext(/** @type {any} */ (legacyCanvas));
      assert.ok(fbCtx);
      assert.equal(fallbackCalls, 2);
    } finally {
      globalThis.ImageData = origImageData;
    }

    // PGXW fast-preview Canvas2D also requests explicit { colorSpace: "srgb" }.
    const pgxwCtxCalls = [];
    const pgxwBytes = session.renderPgxw(0, 96);
    const pgxwCanvas = {
      width: 0,
      height: 0,
      getContext(kind, opts) {
        pgxwCtxCalls.push({ kind, opts });
        return {
          save() {},
          restore() {},
          translate() {},
          beginPath() {},
          rect() {},
          clip() {},
          roundRect() {},
          fill() {},
          fillRect() {},
          strokeRect() {},
          moveTo() {},
          lineTo() {},
          stroke() {},
          fillText() {},
          quadraticCurveTo() {},
          closePath() {},
        };
      },
    };
    renderPgxwToCanvas2D(/** @type {any} */ (pgxwCanvas), pgxwBytes);
    assert.deepEqual(pgxwCtxCalls[0], { kind: "2d", opts: { colorSpace: "srgb" } });

    // WebGPU sRGB + straight-to-premultiplied & opaque alphaMode handling.
    assert.ok(PGX2_WEBGPU_WGSL.includes("c.rgb * c.a"), "premultiplied WGSL must premultiply straight RGBA");
    assert.ok(PGX2_WEBGPU_OPAQUE_WGSL.includes("mix(vec3<f32>(1.0, 1.0, 1.0), c.rgb, c.a)"));

    const origNavigator = Object.getOwnPropertyDescriptor(globalThis, "navigator");
    const gpuConfigCalls = [];
    const shaderSources = [];
    const writeTextureCalls = [];
    const mockDevice = {
      createShaderModule({ code }) {
        shaderSources.push(code);
        return { code };
      },
      createRenderPipeline(desc) {
        return { desc, getBindGroupLayout: () => ({}) };
      },
      createSampler() {
        return {};
      },
      createTexture(desc) {
        return { desc, createView: () => ({}), destroy() {} };
      },
      createBindGroup() {
        return {};
      },
      createCommandEncoder() {
        return {
          beginRenderPass() {
            return { setPipeline() {}, setBindGroup() {}, draw() {}, end() {} };
          },
          finish() {
            return {};
          },
        };
      },
      queue: {
        writeTexture(dst, data, layout, size) {
          writeTextureCalls.push({ dst, byteLength: data.byteLength, layout, size });
        },
        submit() {},
      },
    };
    Object.defineProperty(globalThis, "navigator", {
      value: {
        gpu: {
          getPreferredCanvasFormat: () => "bgra8unorm",
          requestAdapter: async () => ({ requestDevice: async () => mockDevice }),
        },
      },
      configurable: true,
      writable: true,
    });
    try {
      const makeGpuCanvas = () => ({
        width: 0,
        height: 0,
        getContext(kind) {
          if (kind !== "webgpu") return null;
          return {
            configure(cfg) {
              gpuConfigCalls.push(cfg);
            },
            getCurrentTexture: () => ({ createView: () => ({}) }),
          };
        },
      });

      const premulGpu = new WebGpuPageRenderer(/** @type {any} */ (makeGpuCanvas()));
      assert.equal(await premulGpu.init(), "webgpu");
      assert.equal(gpuConfigCalls[0].colorSpace, "srgb");
      assert.equal(gpuConfigCalls[0].alphaMode, "premultiplied");
      assert.equal(shaderSources[0], PGX2_WEBGPU_WGSL);
      const presented = premulGpu.present({
        width: 3,
        height: 2,
        rgba: new Uint8ClampedArray(3 * 2 * 4).fill(128),
      });
      assert.equal(presented, "webgpu");
      assert.equal(writeTextureCalls[0].layout.bytesPerRow, 256);
      premulGpu.dispose();

      const opaqueGpu = new WebGpuPageRenderer(/** @type {any} */ (makeGpuCanvas()), {
        alphaMode: "opaque",
      });
      assert.equal(await opaqueGpu.init(), "webgpu");
      assert.equal(gpuConfigCalls[1].colorSpace, "srgb");
      assert.equal(gpuConfigCalls[1].alphaMode, "opaque");
      assert.equal(shaderSources[1], PGX2_WEBGPU_OPAQUE_WGSL);
      opaqueGpu.dispose();
    } finally {
      if (origNavigator) {
        Object.defineProperty(globalThis, "navigator", origNavigator);
      } else {
        delete /** @type {any} */ (globalThis).navigator;
      }
    }

    // Pixel-accurate vs PGXW fast-preview routing guard + Retina DPI calculation + studio wiring.
    assert.equal(isPixelAccurateRenderMode(PGX2_RENDER_MODE.RGBA8), true);
    assert.equal(isPixelAccurateRenderMode(PGX2_RENDER_MODE.WEBGPU), true);
    assert.equal(isPixelAccurateRenderMode(PGX2_RENDER_MODE.PGXW_PREVIEW), false);
    assert.equal(isPixelAccurateRenderMode("pgxw"), false);

    assert.equal(computeExactRenderDpi(96 * 1.15, 1.5, { widthPt: 595.28, heightPt: 841.89 }), 165.6);
    const cappedA4Dpi = computeExactRenderDpi(96 * 4, 3, { widthPt: 595.28, heightPt: 841.89 });
    assert.ok(cappedA4Dpi > 400 && cappedA4Dpi < 420, `A4 400%x3dpr should cap under 64 MiB: ${cappedA4Dpi}`);

    const studioSrc = fs.readFileSync(path.join(webDir, "studio.js"), "utf8");
    assert.ok(
      studioSrc.includes("renderPageRgbaExactDpiZeroCopy"),
      "studio.js must route pixel-accurate rendering through renderPageRgbaExactDpiZeroCopy"
    );
    assert.ok(
      !studioSrc.includes("Math.round(96 * zoomScale * dpr)"),
      "studio.js must not round Retina DPI to integer"
    );
  } finally {
    session.free();
  }
});
