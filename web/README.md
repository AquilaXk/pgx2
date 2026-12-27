# `pgx2` WebAssembly Studio & Embed Bridge

Node.js 24 or newer (and modern browsers with WebAssembly). Ships a zero-dependency `wasm32-unknown-unknown` `cdylib` (`65` exports [`memory` + `64` C-ABI functions], `0` imports, `64 MiB` document cap), typed ESM entrypoints, zero-copy Canvas2D/WebGPU renderers, React/Vue 3/Web Component adapters, a CSP-safe local browser studio with bundled OFL fonts, and a host office shell `MessagePort` embed contract.

This directory is a private local workspace (`"private": true`); it is not published to the npm registry.

## Local usage

Launch the CSP-safe browser studio (COOP/COEP headers, `default-src 'self'`, zero external CDNs, zero inline scripts) from the repository root:

```bash
npm run dev
```

Rebuild `web/dist/pgx2_wasm.wasm` and regenerate `web/PROVENANCE.json` deterministically:

```bash
npm run build
```

## ESM entrypoint example

```ts
import {
  loadPgx2Wasm,
  WebGpuPageRenderer,
  decodePgxwStream,
} from './src/index.js';

const mod = await loadPgx2Wasm();
const session = mod.createSession();

try {
  const { pageCount } = session.openBytes(pagesBytes);
  if (pageCount === 0) {
    throw new Error('Document rendered zero pages');
  }

  // Zero-copy RGBA8 view backed directly by WebAssembly.Memory
  const frame = session.renderPageRgbaZeroCopy(0, 96);
  const renderer = new WebGpuPageRenderer(canvas);
  await renderer.init();
  renderer.present(frame);

  // Optional PGXW binary command stream
  const pgxw = decodePgxwStream(session.renderPgxw(0, 96));

  // Edit, undo/redo, and export
  session.replaceUtf16(0, 0, 'Reviewed\n');
  const pdf = session.exportPdf();
  const savedPages = session.exportPages();
} finally {
  session.free();
}
```

## Host embed RPC & font bridge

`web/embed/protocol.js` implements the `pgx2-connect` `MessagePort` handshake (`isUsableParentOrigin` strict origin guard) and `31` host shell RPCs (`ready`, `loadFile`, `createBlankDocument`, `exportPages`, `exportPdf`, `exportDocx`, `exportHtml`, `exportEpub`, `exportMarkdown`, `exportPng`, `inspectFile`, `openEncryptedFile`, `verifyBytes`, `getDocumentState`, `notifySaved`, `getPrintPages`, `chrome.set`, `automation.execute`, `setShellContext`, `setDragOver`, `getCaretRect`, `readParagraphRange`, `applyCopilotEdits`, `findText`, `hitTest`, `getSelectionRects`, `formatSelection`, `enableHostFonts`, `hostFontsReply`, `shell_shortcut`, `shell_command`).

```ts
import {
  loadPgx2Wasm,
  Pgx2EmbedBridge,
  installWindowEmbedHandshake,
} from './src/index.js';

const mod = await loadPgx2Wasm();
const session = mod.createSession();
const bridge = new Pgx2EmbedBridge({
  runtime: session,
  onShellCommand(command) {
    return `handled:${command}`;
  },
});

const dispose = installWindowEmbedHandshake(bridge);
```

`web/embed/host-fonts.js` provides `HostFontsBridge` (`host-fonts-v1`, `schemaVersion: 1`) so an embedded guest can request `list` and `read` font bytes over `MessagePort` and register them into the WASM session with `session.registerFontBytes(...)`.

Framework adapters live under `web/src/adapters/react.js`, `web/src/adapters/vue.js`, and `web/src/adapters/web-component.js`.

## Verification

From the repository root:

```bash
npm run verify:provenance      # fail-closed SHA-256 check against PROVENANCE.json (0 host paths)
npm test                       # Node/WASM E2E + 100.000% 0-LSB native CLI PNG == WASM RGBA8 parity
node web/dev-server.mjs --check
```
