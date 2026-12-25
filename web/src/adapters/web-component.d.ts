import type { Pgx2Session, Pgx2ZeroCopyFrame } from "../pgx2-wasm.d.ts";

export declare class Pgx2ViewerElement extends HTMLElement {
  init(wasmSource?: Uint8Array | ArrayBuffer | URL | string): Promise<Pgx2Session>;
  loadBytes(bytes: Uint8Array): { pageCount: number };
  renderPage(pageIndex?: number, dpi?: number): Pgx2ZeroCopyFrame | undefined;
}

export declare function definePgx2ViewerElement(tagName?: string): typeof Pgx2ViewerElement;
