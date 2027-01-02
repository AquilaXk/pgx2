export {
  PGX2_MAX_DOCUMENT_BYTES,
  loadPgx2Wasm,
  Pgx2WasmModule,
  Pgx2Session,
} from "./pgx2-wasm.js";

export {
  PGXW_OP,
  PGX2_RENDER_MODE,
  PGX2_WEBGPU_WGSL,
  PGX2_WEBGPU_OPAQUE_WGSL,
  isPixelAccurateRenderMode,
  computeExactRenderDpi,
  getSrgbCanvas2DContext,
  isWebGpuSupported,
  swapCanvasElement,
  decodePgxwStream,
  blitRgbaToCanvas2D,
  renderPgxwToCanvas2D,
  WebGpuPageRenderer,
} from "./renderer.js";

export {
  PGX2_EMBED_PROTOCOL_VERSION,
  PGX2_MAX_FILE_BYTES,
  PGX2_DEFAULT_CAPABILITIES,
  isUsableParentOrigin,
  Pgx2EmbedBridge,
  installWindowEmbedHandshake,
} from "../embed/protocol.js";

export {
  HOST_FONTS_PROTOCOL,
  HostFontsBridge,
} from "../embed/host-fonts.js";
