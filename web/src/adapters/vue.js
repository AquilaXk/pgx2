/**
 * Vue 3 adapter for pgx2-wasm.
 */
import { loadPgx2Wasm } from "../pgx2-wasm.js";
import { blitRgbaToCanvas2D } from "../renderer.js";

/**
 * Create a Vue 3 composable and `<Pgx2Viewer>` component bound to the caller's Vue runtime.
 * @param {any} Vue
 */
export function createPgx2VueAdapter(Vue) {
  function usePgx2Document({ wasmSource, initialBytes, dpi = 96 } = {}) {
    const session = Vue.shallowRef(null);
    const state = Vue.ref(null);
    const error = Vue.ref(null);

    Vue.onMounted(async () => {
      try {
        const mod = await loadPgx2Wasm(wasmSource);
        const s = mod.createSession();
        if (initialBytes) {
          s.openBytes(initialBytes);
        } else {
          s.createBlank();
        }
        session.value = s;
        state.value = s.getState();
        error.value = null;
      } catch (err) {
        error.value = err;
      }
    });

    Vue.onUnmounted(() => {
      if (session.value) {
        session.value.free();
        session.value = null;
      }
    });

    function loadBytes(bytes) {
      if (!session.value) return;
      try {
        if (bytes) {
          session.value.openBytes(bytes);
        } else {
          session.value.createBlank();
        }
        state.value = session.value.getState();
        error.value = null;
      } catch (err) {
        error.value = err;
      }
    }

    function renderToCanvas(canvas, pageIndex = 0, targetDpi = dpi) {
      if (!session.value || !canvas) return;
      const frame =
        typeof session.value.renderPageRgbaExactDpiZeroCopy === "function"
          ? session.value.renderPageRgbaExactDpiZeroCopy(pageIndex, targetDpi)
          : session.value.renderPageRgbaZeroCopy(pageIndex, targetDpi);
      blitRgbaToCanvas2D(canvas, frame);
    }

    return { session, state, error, loadBytes, renderToCanvas };
  }

  const Pgx2Viewer = {
    name: "Pgx2Viewer",
    props: {
      wasmSource: { type: [String, Object], default: undefined },
      bytes: { type: Uint8Array, default: undefined },
      pageIndex: { type: Number, default: 0 },
      dpi: { type: Number, default: 96 },
    },
    setup(props) {
      const canvasEl = Vue.ref(null);
      const { session, state, error, loadBytes, renderToCanvas } = usePgx2Document({
        wasmSource: props.wasmSource,
        initialBytes: props.bytes,
        dpi: props.dpi,
      });

      Vue.watch(
        () => props.bytes,
        (nextBytes) => {
          if (session.value) {
            loadBytes(nextBytes);
          }
        }
      );

      Vue.watch(
        [session, state, canvasEl, () => props.pageIndex, () => props.dpi],
        () => {
          if (session.value && canvasEl.value) {
            renderToCanvas(canvasEl.value, props.pageIndex, props.dpi);
          }
        }
      );

      return () =>
        error.value
          ? Vue.h("div", { class: "pgx2-error" }, String(error.value))
          : Vue.h("canvas", { ref: canvasEl, class: "pgx2-canvas" });
    },
  };

  return { usePgx2Document, Pgx2Viewer };
}
