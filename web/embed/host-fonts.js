/**
 * Host Office Shell Fonts Bridge (host-fonts-v1) — ESM Runtime.
 * Canonical wire schema: `{ schemaVersion: 1, reason: 'shell_fonts', requestId, op: 'list' | 'read', list, data }`
 * with backward compatibility for legacy `faces` / `bytes` payloads.
 */

export const HOST_FONTS_PROTOCOL = "host-fonts-v1";
export const HOST_FONTS_SCHEMA_VERSION = 1;

export class HostFontsBridge {
  /** @param {MessagePort} port */
  constructor(port) {
    this.port = port;
    this.pending = new Map();
    this.nextId = 1;
    this.loadedKeys = new Set();
  }

  /** @param {unknown} data */
  handleHostMessage(data) {
    if (!data || typeof data !== "object") return false;
    const msg = /** @type {Record<string, unknown>} */ (data);
    if (msg.reason !== "shell_fonts" || typeof msg.requestId !== "string") return false;
    const entry = this.pending.get(msg.requestId);
    if (!entry) return false;
    this.pending.delete(msg.requestId);
    if (msg.schemaVersion !== undefined && msg.schemaVersion !== HOST_FONTS_SCHEMA_VERSION) {
      entry.reject(
        new Error(
          `host-fonts-v1 unsupported schemaVersion '${String(msg.schemaVersion)}' (expected ${HOST_FONTS_SCHEMA_VERSION})`
        )
      );
      return true;
    }
    const hasPayload =
      Array.isArray(msg.list) ||
      Array.isArray(msg.faces) ||
      msg.data instanceof ArrayBuffer ||
      msg.bytes instanceof ArrayBuffer;
    const succeeded = msg.ok === true || (msg.ok === undefined && !msg.error && hasPayload);
    if (succeeded) {
      entry.resolve(msg);
    } else {
      entry.reject(new Error(String(msg.error || "host-fonts-v1 request failed")));
    }
    return true;
  }

  /** @param {Record<string, unknown>} req */
  sendRequest(req) {
    const requestId = `hf-${this.nextId++}`;
    return new Promise((resolve, reject) => {
      this.pending.set(requestId, { resolve, reject });
      this.port.postMessage({
        schemaVersion: HOST_FONTS_SCHEMA_VERSION,
        reason: "shell_fonts",
        requestId,
        ...req,
      });
    });
  }

  async listFonts() {
    const res = await this.sendRequest({ op: "list" });
    if (Array.isArray(res.list)) return res.list;
    if (Array.isArray(res.faces)) return res.faces;
    return [];
  }

  /**
   * @param {string} face
   * @param {number} [faceIndex]
   * @param {number} [revision]
   */
  async readFontBytes(face, faceIndex = 0, revision = 1) {
    const res = await this.sendRequest({ op: "read", face, family: face, faceIndex, revision });
    const rawBuf =
      res.data instanceof ArrayBuffer
        ? res.data
        : res.bytes instanceof ArrayBuffer
          ? res.bytes
          : null;
    if (!rawBuf || rawBuf.byteLength === 0) {
      throw new Error(`host-fonts-v1 returned empty font payload for '${face}'`);
    }
    return {
      family: typeof res.family === "string" ? res.family : face,
      faceIndex: typeof res.faceIndex === "number" ? res.faceIndex : faceIndex,
      bytes: new Uint8Array(rawBuf),
    };
  }

  /**
   * @param {{ registerFontBytes(family: string, bytes: Uint8Array, faceIndex?: number): void }} registrar
   * @param {string} face
   * @param {number} [faceIndex]
   */
  async loadAndRegister(registrar, face, faceIndex = 0) {
    const key = `${face}#${faceIndex}`;
    if (this.loadedKeys.has(key)) {
      return { family: face, bytes: 0, cached: true };
    }
    const font = await this.readFontBytes(face, faceIndex);
    registrar.registerFontBytes(font.family, font.bytes, font.faceIndex);
    if (typeof globalThis.FontFace === "function" && typeof document !== "undefined" && document.fonts) {
      try {
        const ff = new globalThis.FontFace(font.family, font.bytes.slice().buffer);
        await ff.load();
        document.fonts.add(ff);
      } catch {
        // Non-fatal; WASM engine already received exact SFNT bytes.
      }
    }
    this.loadedKeys.add(key);
    return { family: font.family, bytes: font.bytes.byteLength, cached: false };
  }
}
