export declare const HOST_FONTS_PROTOCOL: "host-fonts-v1";

export interface HostFontDescriptor {
  family: string;
  postscriptName?: string;
  weight?: number;
  italic?: boolean;
  faceIndex?: number;
  revision?: number;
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
