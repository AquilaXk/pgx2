#!/usr/bin/env node
/**
 * Zero-dependency CSP-safe static dev server for pgx2-wasm studio.
 * Enforces strict CSP (no 'unsafe-eval', no external CDN origins, no inline scripts).
 * Supports `--check` for automated fail-closed HTTP/CSP/COOP/COEP self-verification.
 */
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const PORT = Number(process.env.PORT || 4173);
const HOST = process.env.HOST || "127.0.0.1";

const MIME = {
  ".html": "text/html; charset=utf-8",
  ".js": "application/javascript; charset=utf-8",
  ".mjs": "application/javascript; charset=utf-8",
  ".ts": "text/plain; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".json": "application/json; charset=utf-8",
  ".wasm": "application/wasm",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".ttf": "font/ttf",
  ".otf": "font/otf",
  ".ttc": "font/collection",
  ".woff2": "font/woff2",
  ".txt": "text/plain; charset=utf-8",
  ".pages": "application/octet-stream",
};

const CSP = [
  "default-src 'self'",
  "script-src 'self' 'wasm-unsafe-eval'",
  "style-src 'self'",
  "img-src 'self' blob: data:",
  "font-src 'self' blob: data:",
  "connect-src 'self'",
  "object-src 'none'",
  "base-uri 'none'",
].join("; ");

export function createDevServer(rootDir = __dirname) {
  const resolvedRoot = path.resolve(rootDir);
  const bundledFontsRoot = path.resolve(resolvedRoot, "..", "assets", "fonts");

  return http.createServer((req, res) => {
    const rawUrl = (req.url || "/").split("?")[0];
    let decodedUrl;
    try {
      decodedUrl = decodeURIComponent(rawUrl);
    } catch {
      res.writeHead(400, { "Content-Type": "text/plain; charset=utf-8" });
      res.end("Bad Request");
      return;
    }
    if (decodedUrl.includes("\0")) {
      res.writeHead(400, { "Content-Type": "text/plain; charset=utf-8" });
      res.end("Bad Request");
      return;
    }

    let safePath;
    if (decodedUrl.startsWith("/assets/fonts/")) {
      const fontRel = decodedUrl.slice("/assets/fonts/".length);
      if (!fontRel || fontRel.includes("/") || fontRel.includes("\\") || fontRel.includes("..")) {
        res.writeHead(403, { "Content-Type": "text/plain; charset=utf-8" });
        res.end("Forbidden");
        return;
      }
      safePath = path.resolve(bundledFontsRoot, fontRel);
      if (safePath !== bundledFontsRoot && !safePath.startsWith(bundledFontsRoot + path.sep)) {
        res.writeHead(403, { "Content-Type": "text/plain; charset=utf-8" });
        res.end("Forbidden");
        return;
      }
    } else {
      const relPath = decodedUrl === "/" ? "index.html" : decodedUrl.replace(/^\/+/, "");
      safePath = path.resolve(resolvedRoot, relPath);
      if (safePath !== resolvedRoot && !safePath.startsWith(resolvedRoot + path.sep)) {
        res.writeHead(403, { "Content-Type": "text/plain; charset=utf-8" });
        res.end("Forbidden");
        return;
      }
    }

    if (!fs.existsSync(safePath) || !fs.statSync(safePath).isFile()) {
      res.writeHead(404, { "Content-Type": "text/plain; charset=utf-8" });
      res.end("Not Found");
      return;
    }

    const ext = path.extname(safePath).toLowerCase();
    res.writeHead(200, {
      "Content-Type": MIME[ext] || "application/octet-stream",
      "Content-Security-Policy": CSP,
      "Cross-Origin-Opener-Policy": "same-origin",
      "Cross-Origin-Embedder-Policy": "require-corp",
      "X-Content-Type-Options": "nosniff",
      "Cache-Control": "no-store",
    });
    fs.createReadStream(safePath).pipe(res);
  });
}

export async function runSelfCheck(rootDir = __dirname) {
  const srv = createDevServer(rootDir);
  await new Promise((resolve) => srv.listen(0, "127.0.0.1", resolve));
  try {
    const addr = srv.address();
    if (!addr || typeof addr !== "object") {
      throw new Error("Failed to bind ephemeral port");
    }
    const base = `http://127.0.0.1:${addr.port}`;
    const routes = [
      ["/", "text/html"],
      ["/studio.js", "application/javascript"],
      ["/studio.css", "text/css"],
      ["/src/index.js", "application/javascript"],
      ["/dist/pgx2_wasm.wasm", "application/wasm"],
      ["/PROVENANCE.json", "application/json"],
      ["/assets/fonts/Carlito-Regular.ttf", "font/ttf"],
      ["/assets/fonts/LiberationSans-Regular.ttf", "font/ttf"],
      ["/assets/fonts/LiberationMono-Regular.ttf", "font/ttf"],
      ["/assets/fonts/LiberationSerif-Regular.ttf", "font/ttf"],
      ["/assets/fonts/DejaVuSans.ttf", "font/ttf"],
      ["/assets/fonts/NotoSansKR-Subset-Regular.ttf", "font/ttf"],
      ["/assets/fonts/NotoSansKR-Subset-Bold.ttf", "font/ttf"],
    ];
    for (const [route, expectedMime] of routes) {
      const resp = await fetch(`${base}${route}`);
      if (resp.status !== 200) {
        throw new Error(`Route ${route} returned HTTP ${resp.status}`);
      }
      const ct = resp.headers.get("content-type") || "";
      if (!ct.includes(expectedMime)) {
        throw new Error(`Route ${route} expected MIME '${expectedMime}', got '${ct}'`);
      }
      const csp = resp.headers.get("content-security-policy") || "";
      if (!csp.includes("default-src 'self'") || csp.includes("'unsafe-eval'")) {
        throw new Error(`Route ${route} violated strict CSP: ${csp}`);
      }
      if (resp.headers.get("cross-origin-opener-policy") !== "same-origin") {
        throw new Error(`Route ${route} missing COOP same-origin`);
      }
      if (resp.headers.get("cross-origin-embedder-policy") !== "require-corp") {
        throw new Error(`Route ${route} missing COEP require-corp`);
      }
      const body = await resp.arrayBuffer();
      if (body.byteLength === 0) {
        throw new Error(`Route ${route} returned empty body`);
      }
    }
    const travResp = await fetch(`${base}/assets/fonts/..%2F..%2FCargo.toml`);
    if (travResp.status !== 403) {
      throw new Error(`Expected 403 for traversal route, got ${travResp.status}`);
    }
    const nulResp = await fetch(`${base}/index.html%00.js`);
    if (nulResp.status !== 400 && nulResp.status !== 403) {
      throw new Error(`Expected 400/403 for NUL byte route, got ${nulResp.status}`);
    }
    console.log(`DEV_SERVER_CHECK_OK routes=${routes.length} csp=strict coop=same-origin coep=require-corp`);
  } finally {
    await new Promise((resolve) => srv.close(resolve));
  }
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  if (process.argv.includes("--check")) {
    runSelfCheck(__dirname).catch((err) => {
      console.error(`DEV_SERVER_CHECK_FAIL: ${err instanceof Error ? err.message : String(err)}`);
      process.exit(1);
    });
  } else {
    const server = createDevServer(__dirname);
    server.listen(PORT, HOST, () => {
      console.log(`pgx2-studio dev server listening on http://${HOST}:${PORT}`);
    });
  }
}
