export declare const PGXW_OP: {
  readonly BEGIN_FRAME: 0x01;
  readonly SET_SCISSOR_TILE: 0x02;
  readonly CLEAR_RECT_RGBA: 0x03;
  readonly FILL_RECT_RGBA: 0x04;
  readonly STROKE_LINE_RGBA: 0x05;
  readonly DRAW_TEXT_RUN_UTF8: 0x06;
  readonly DRAW_SVG_FRAGMENT_UTF8: 0x07;
  readonly END_FRAME_CHECKSUM64: 0x7f;
};

export interface DecodedPgxwStream {
  version: number;
  commands: Array<Record<string, unknown>>;
}

export declare const PGX2_WEBGPU_WGSL: string;
export declare function isWebGpuSupported(): boolean;
export declare function swapCanvasElement(canvas: HTMLCanvasElement): HTMLCanvasElement;

export declare function decodePgxwStream(bytes: Uint8Array): DecodedPgxwStream;

export declare function blitRgbaToCanvas2D(
  canvas: HTMLCanvasElement,
  frame: { width: number; height: number; rgba: Uint8ClampedArray | Uint8Array }
): void;

export declare function renderPgxwToCanvas2D(
  canvas: HTMLCanvasElement,
  pgxwBytes: Uint8Array
): number;

export declare class WebGpuPageRenderer {
  readonly canvas: HTMLCanvasElement;
  backend: "uninitialized" | "webgpu" | "canvas2d";
  constructor(canvas: HTMLCanvasElement);
  init(): Promise<"webgpu" | "canvas2d">;
  present(frame: { width: number; height: number; rgba: Uint8ClampedArray | Uint8Array }): "webgpu" | "canvas2d";
  dispose(): void;
}
