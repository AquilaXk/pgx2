/**
 * Vue 3 adapter for @consorsoffice/pgx2-wasm.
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

    function renderToCanvas(canvas, pageIndex = 0) {
      if (!session.value || !canvas) return;
      const frame = session.value.renderPageRgbaZeroCopy(pageIndex, dpi);
      blitRgbaToCanvas2D(canvas, frame);
    }

    return { session, state, error, renderToCanvas };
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
      const { session, error, renderToCanvas } = usePgx2Document({
        wasmSource: props.wasmSource,
        initialBytes: props.bytes,
        dpi: props.dpi,
      });

      Vue.watch([session, canvasEl, () => props.pageIndex], () => {
        if (session.value && canvasEl.value) {
          renderToCanvas(canvasEl.value, props.pageIndex);
        }
      });

      return () =>
        error.value
          ? Vue.h("div", { class: "pgx2-error" }, String(error.value))
          : Vue.h("canvas", { ref: canvasEl, class: "pgx2-canvas" });
    },
  };

  return { usePgx2Document, Pgx2Viewer };
}
