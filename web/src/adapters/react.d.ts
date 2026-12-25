import type { Pgx2Session, Pgx2SessionState } from "../pgx2-wasm.d.ts";

export interface UsePgx2Options {
  wasmSource?: Uint8Array | ArrayBuffer | URL | string;
  initialBytes?: Uint8Array;
  dpi?: number;
}

export interface Pgx2ReactAdapter {
  usePgx2Document(opts?: UsePgx2Options): {
    session: Pgx2Session | null;
    state: Pgx2SessionState | null;
    error: unknown;
    renderToCanvas: (canvas: HTMLCanvasElement | null, pageIndex?: number) => void;
  };
  Pgx2CanvasViewer: (props: {
    wasmSource?: Uint8Array | ArrayBuffer | URL | string;
    bytes?: Uint8Array;
    pageIndex?: number;
    dpi?: number;
    className?: string;
  }) => unknown;
}

export declare function createPgx2ReactAdapter(React: unknown): Pgx2ReactAdapter;
