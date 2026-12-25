export declare function createPgx2VueAdapter(Vue: unknown): {
  usePgx2Document: (opts?: {
    wasmSource?: Uint8Array | ArrayBuffer | URL | string;
    initialBytes?: Uint8Array;
    dpi?: number;
  }) => {
    session: unknown;
    state: unknown;
    error: unknown;
    renderToCanvas: (canvas: HTMLCanvasElement | null, pageIndex?: number) => void;
  };
  Pgx2Viewer: Record<string, unknown>;
};
