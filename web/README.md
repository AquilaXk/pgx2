# `@aquilaxk/pgx2-wasm`

Node.js 24 or newer (and modern browsers with WebAssembly). Ships a zero-dependency `wasm32-unknown-unknown` `cdylib` (`33` exports, `0` imports, `64 MiB` document cap), typed ESM entrypoints, zero-copy Canvas2D/WebGPU renderers, React/Vue 3/Web Component adapters, and a host office shell `MessagePort` embed contract.

## Install

```bash
npm install @aquilaxk/pgx2-wasm
```

## Quick start

```ts
import {
  loadPgx2Wasm,
  WebGpuPageRenderer,
  decodePgxwStream,
} from '@aquilaxk/pgx2-wasm';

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

`@aquilaxk/pgx2-wasm/embed/protocol` implements the `pgx2-connect` `MessagePort` handshake (`isUsableParentOrigin` strict origin guard) and `19/19` host shell RPCs (`ready`, `loadFile`, `createBlankDocument`, `exportPages`, `exportPdf`, `exportDocx`, `exportHtml`, `verifyBytes`, `getDocumentState`, `notifySaved`, `getPrintPages`, `chrome.set`, `automation.execute`, `setShellContext`, `setDragOver`, `getCaretRect`, `readParagraphRange`, `applyCopilotEdits`, `enableHostFonts`/`hostFontsReply`, `shell_shortcut`, `shell_command`).

```ts
import {
  loadPgx2Wasm,
  Pgx2EmbedBridge,
  installWindowEmbedHandshake,
} from '@aquilaxk/pgx2-wasm';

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

`@aquilaxk/pgx2-wasm/embed/host-fonts` provides `HostFontsBridge` (`host-fonts-v1`, `schemaVersion: 1`) so an embedded guest can request `list` and `read` font bytes over `MessagePort` and register them into the WASM session with `session.registerFontBytes(...)`.

Framework adapters are exported at `@aquilaxk/pgx2-wasm/adapters/react`, `@aquilaxk/pgx2-wasm/adapters/vue`, and `@aquilaxk/pgx2-wasm/adapters/web-component`.

## Verification

From the repository root:

```bash
npm run verify:provenance      # fail-closed SHA-256 check against PROVENANCE.json (0 host paths)
npm test                       # Node/WASM E2E + 100.000% 0-LSB native CLI PNG == WASM RGBA8 parity
node web/dev-server.mjs --check
npm run pack:check             # inspect tarball contents before publishing
```
