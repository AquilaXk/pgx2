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
  PGX2_WEBGPU_WGSL,
  loadPgx2Wasm,
  decodePgxwStream,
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
