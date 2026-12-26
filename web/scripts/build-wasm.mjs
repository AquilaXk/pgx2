#!/usr/bin/env node
/**
 * Deterministic build script for pgx2-wasm.
 * Compiles crates/pgx2-wasm for wasm32-unknown-unknown (--release --locked),
 * copies pgx2_wasm.wasm into web/dist/pgx2_wasm.wasm, and writes PROVENANCE.json.
 */
import crypto from "node:crypto";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const webDir = path.resolve(__dirname, "..");
const repoDir = path.resolve(webDir, "..");

const rustflags = `--remap-path-prefix=${repoDir}=/pgx2`;
const sanitizedRustflags = "--remap-path-prefix=$WORKSPACE=/pgx2";
const buildCmd =
  "CARGO_BUILD_JOBS=2 cargo build -p pgx2-wasm --target wasm32-unknown-unknown --release --locked";

console.log(`[pgx2-wasm] Building: ${buildCmd}`);
execFileSync(
  "cargo",
  ["build", "-p", "pgx2-wasm", "--target", "wasm32-unknown-unknown", "--release", "--locked"],
  {
    cwd: repoDir,
    stdio: "inherit",
    env: {
      ...process.env,
      CARGO_BUILD_JOBS: process.env.CARGO_BUILD_JOBS || "2",
      RUSTFLAGS: process.env.RUSTFLAGS ? `${process.env.RUSTFLAGS} ${rustflags}` : rustflags,
    },
  }
);

const cargoTargetDir = JSON.parse(
  execFileSync("cargo", ["metadata", "--format-version", "1", "--no-deps"], {
    cwd: repoDir,
    encoding: "utf8",
  })
).target_directory;
const srcWasm = path.join(cargoTargetDir, "wasm32-unknown-unknown", "release", "pgx2_wasm.wasm");
if (!fs.existsSync(srcWasm)) {
  throw new Error(`Expected compiled WASM binary at ${srcWasm}`);
}

const distDir = path.join(webDir, "dist");
fs.mkdirSync(distDir, { recursive: true });
const dstWasm = path.join(distDir, "pgx2_wasm.wasm");
fs.copyFileSync(srcWasm, dstWasm);

const licenseSrc = path.join(repoDir, "LICENSE");
const licenseDst = path.join(webDir, "LICENSE");
if (fs.existsSync(licenseSrc)) {
  fs.copyFileSync(licenseSrc, licenseDst);
}

const rustcVersion = execFileSync("rustc", ["--version"], { encoding: "utf8" }).trim();
const gitCommit = execFileSync("git", ["rev-parse", "HEAD"], { cwd: repoDir, encoding: "utf8" }).trim();
const pkg = JSON.parse(fs.readFileSync(path.join(webDir, "package.json"), "utf8"));

const artifactRelPaths = [
  "dist/pgx2_wasm.wasm",
  "src/index.js",
  "src/index.d.ts",
  "src/pgx2-wasm.js",
  "src/pgx2-wasm.d.ts",
  "src/renderer.js",
  "src/renderer.d.ts",
  "embed/protocol.ts",
  "embed/protocol.js",
  "embed/protocol.d.ts",
  "embed/host-fonts.ts",
  "embed/host-fonts.js",
  "embed/host-fonts.d.ts",
  "src/adapters/react.js",
  "src/adapters/react.d.ts",
  "src/adapters/vue.js",
  "src/adapters/vue.d.ts",
  "src/adapters/web-component.js",
  "src/adapters/web-component.d.ts",
  "index.html",
  "studio.css",
  "studio.js",
  "dev-server.mjs",
  "LICENSE",
];

const artifacts = artifactRelPaths.map((rel) => {
  const full = path.join(webDir, rel);
  const buf = fs.readFileSync(full);
  return {
    path: rel,
    bytes: buf.byteLength,
    sha256: crypto.createHash("sha256").update(buf).digest("hex"),
  };
});

const provenance = {
  schemaVersion: 1,
  package: pkg.name,
  version: pkg.version,
  license: pkg.license,
  commit: gitCommit,
  rustToolchain: rustcVersion,
  target: "wasm32-unknown-unknown",
  rustflags: sanitizedRustflags,
  buildCommand: buildCmd,
  artifacts,
};

const provPath = path.join(webDir, "PROVENANCE.json");
fs.writeFileSync(provPath, JSON.stringify(provenance, null, 2) + "\n", "utf8");
console.log(
  `[pgx2-wasm] Wrote ${dstWasm} (${artifacts[0].bytes} bytes) and ${provPath} (${artifacts.length} artifacts)`
);
