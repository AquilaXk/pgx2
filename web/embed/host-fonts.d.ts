export declare const HOST_FONTS_PROTOCOL: "host-fonts-v1";
export declare const HOST_FONTS_SCHEMA_VERSION: 1;

export interface HostFontDescriptor {
  family: string;
  postscriptName?: string;
  weight?: number;
  italic?: boolean;
  faceIndex?: number;
  revision?: number;
}

export interface HostFontsRequest {
  schemaVersion: 1;
  reason: "shell_fonts";
  requestId: string;
  op: "list" | "read";
  face?: string;
  family?: string;
  faceIndex?: number;
  revision?: number;
}

export interface HostFontsResponse {
  schemaVersion?: 1;
  reason: "shell_fonts";
  requestId: string;
  op?: "list" | "read";
  ok?: boolean;
  list?: HostFontDescriptor[];
  data?: ArrayBuffer;
  faces?: HostFontDescriptor[];
  bytes?: ArrayBuffer;
  family?: string;
  faceIndex?: number;
  error?: string;
}

export interface WasmFontRegistrar {
  registerFontBytes(family: string, bytes: Uint8Array, faceIndex?: number): void;
}

export declare class HostFontsBridge {
  constructor(port: MessagePort);
  handleHostMessage(data: unknown): boolean;
  listFonts(): Promise<HostFontDescriptor[]>;
  readFontBytes(
    face: string,
    faceIndex?: number,
    revision?: number
  ): Promise<{ family: string; faceIndex: number; bytes: Uint8Array }>;
  loadAndRegister(
    registrar: WasmFontRegistrar,
    face: string,
    faceIndex?: number
  ): Promise<{ family: string; bytes: number; cached: boolean }>;
}
