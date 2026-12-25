#!/usr/bin/env node
/**
 * Fail-Closed PROVENANCE.json verifier for @consorsoffice/pgx2-wasm.
 * Verifies schemaVersion, required metadata fields, and exact byte length + SHA-256
 * digest for every listed deliverable artifact.
 */
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));

export function verifyProvenance(webDir = __dirname) {
  const provPath = path.join(webDir, "PROVENANCE.json");
  if (!fs.existsSync(provPath)) {
    throw new Error(`PROVENANCE_MISSING: ${provPath} does not exist`);
  }
  const raw = fs.readFileSync(provPath, "utf8");
  const prov = JSON.parse(raw);

  if (prov.schemaVersion !== 1) {
    throw new Error(`PROVENANCE_SCHEMA: expected schemaVersion=1, got ${prov.schemaVersion}`);
  }
  if (/\/(?:Volumes|Users|home)\//.test(raw) || /[A-Za-z]:\\\\/.test(raw)) {
    throw new Error("PROVENANCE_HOST_PATH_LEAK: PROVENANCE.json must not contain local host paths");
  }
  for (const field of ["package", "version", "commit", "rustToolchain", "target", "buildCommand", "artifacts"]) {
    if (!prov[field]) {
      throw new Error(`PROVENANCE_FIELD_MISSING: required field '${field}' is absent`);
    }
  }
  if (!Array.isArray(prov.artifacts) || prov.artifacts.length === 0) {
    throw new Error("PROVENANCE_ARTIFACTS_EMPTY: artifacts list must be non-empty");
  }

  let hasWasm = false;
  const verified = [];
  for (const entry of prov.artifacts) {
    if (!entry.path || typeof entry.bytes !== "number" || typeof entry.sha256 !== "string") {
      throw new Error(`PROVENANCE_ENTRY_INVALID: ${JSON.stringify(entry)}`);
    }
    const rel = entry.path;
    if (path.isAbsolute(rel) || rel.includes("..")) {
      throw new Error(`PROVENANCE_PATH_TRAVERSAL: illegal artifact path '${rel}'`);
    }
    const full = path.join(webDir, rel);
    if (!fs.existsSync(full)) {
      throw new Error(`PROVENANCE_ARTIFACT_MISSING: ${rel}`);
    }
    const buf = fs.readFileSync(full);
    if (buf.length !== entry.bytes) {
      throw new Error(
        `PROVENANCE_SIZE_MISMATCH: ${rel} expected ${entry.bytes} bytes, got ${buf.length}`
      );
    }
    const sha256 = crypto.createHash("sha256").update(buf).digest("hex");
    if (sha256 !== entry.sha256) {
      throw new Error(
        `PROVENANCE_SHA256_MISMATCH: ${rel} expected ${entry.sha256}, got ${sha256}`
      );
    }
    if (rel.endsWith(".wasm")) {
      if (buf.length < 8 || buf[0] !== 0x00 || buf[1] !== 0x61 || buf[2] !== 0x73 || buf[3] !== 0x6d) {
        throw new Error(`PROVENANCE_WASM_MAGIC_INVALID: ${rel} is not a valid WebAssembly binary`);
      }
      hasWasm = true;
    }
    verified.push({ path: rel, bytes: buf.length, sha256 });
  }

  if (!hasWasm) {
    throw new Error("PROVENANCE_NO_WASM: PROVENANCE.json must include a compiled .wasm artifact");
  }
  return { ok: true, count: verified.length, verified, commit: prov.commit, version: prov.version };
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    const res = verifyProvenance(__dirname);
    console.log(
      `PROVENANCE_OK: verified ${res.count} artifacts (version=${res.version}, commit=${res.commit})`
    );
  } catch (err) {
    console.error(`PROVENANCE_FAIL: ${err instanceof Error ? err.message : String(err)}`);
    process.exit(1);
  }
}
