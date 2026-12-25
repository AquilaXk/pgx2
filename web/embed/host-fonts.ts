/**
 * ConsorsOffice Host Fonts Bridge (host-fonts-v1, PD-128).
 * Enables opaque-origin sandboxed iframes to request host system font bytes
 * over MessagePort (transferable ArrayBuffer) and inject them into pgx2-wasm
 * plus the browser FontFaceSet.
 */

export const HOST_FONTS_PROTOCOL = "host-fonts-v1" as const;

export interface HostFontDescriptor {
  family: string;
  postscriptName?: string;
  weight?: number;
  italic?: boolean;
  faceIndex?: number;
  revision?: number;
}

export interface HostFontsRequest {
  reason: "shell_fonts";
  requestId: string;
  op: "list" | "read";
  face?: string;
  faceIndex?: number;
  revision?: number;
}

export interface HostFontsResponse {
  reason: "shell_fonts";
  requestId: string;
  ok: boolean;
  faces?: HostFontDescriptor[];
  family?: string;
  faceIndex?: number;
  bytes?: ArrayBuffer;
  error?: string;
}

export interface WasmFontRegistrar {
  registerFontBytes(family: string, bytes: Uint8Array, faceIndex?: number): void;
}

export class HostFontsBridge {
  private readonly port: MessagePort;
  private readonly pending = new Map<
    string,
    { resolve: (v: HostFontsResponse) => void; reject: (e: Error) => void }
  >();
  private nextId = 1;
  private readonly loadedKeys = new Set<string>();

  constructor(port: MessagePort) {
    this.port = port;
  }

  handleHostMessage(data: unknown): boolean {
    if (!data || typeof data !== "object") return false;
    const msg = data as Partial<HostFontsResponse>;
    if (msg.reason !== "shell_fonts" || typeof msg.requestId !== "string") return false;
    const entry = this.pending.get(msg.requestId);
    if (!entry) return false;
    this.pending.delete(msg.requestId);
    if (msg.ok) {
      entry.resolve(msg as HostFontsResponse);
    } else {
      entry.reject(new Error(msg.error ?? "host-fonts-v1 request failed"));
    }
    return true;
  }

  private sendRequest(req: Omit<HostFontsRequest, "reason" | "requestId">): Promise<HostFontsResponse> {
    const requestId = `hf-${this.nextId++}`;
    return new Promise((resolve, reject) => {
      this.pending.set(requestId, { resolve, reject });
      const payload: HostFontsRequest = { reason: "shell_fonts", requestId, ...req };
      this.port.postMessage(payload);
    });
  }

  async listFonts(): Promise<HostFontDescriptor[]> {
    const res = await this.sendRequest({ op: "list" });
    return Array.isArray(res.faces) ? res.faces : [];
  }

  async readFontBytes(face: string, faceIndex = 0, revision = 1): Promise<{
    family: string;
    faceIndex: number;
    bytes: Uint8Array;
  }> {
    const res = await this.sendRequest({ op: "read", face, faceIndex, revision });
    if (!(res.bytes instanceof ArrayBuffer) || res.bytes.byteLength === 0) {
      throw new Error(`host-fonts-v1 returned empty font payload for '${face}'`);
    }
    return {
      family: res.family ?? face,
      faceIndex: res.faceIndex ?? faceIndex,
      bytes: new Uint8Array(res.bytes),
    };
  }

  async loadAndRegister(
    registrar: WasmFontRegistrar,
    face: string,
    faceIndex = 0
  ): Promise<{ family: string; bytes: number; cached: boolean }> {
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
        // Non-fatal in headless or synthetic font environments; WASM already has exact SFNT bytes.
      }
    }
    this.loadedKeys.add(key);
    return { family: font.family, bytes: font.bytes.byteLength, cached: false };
  }
}
