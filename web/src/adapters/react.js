/**
 * React adapter for @consorsoffice/pgx2-wasm (zero build-time JSX dependency;
 * works directly in React 18/19 ESM and Next.js client components).
 */
import { loadPgx2Wasm } from "../pgx2-wasm.js";
import { blitRgbaToCanvas2D } from "../renderer.js";

/**
 * Create a React hook & viewer component bound to the caller's React runtime.
 * @param {any} React
 */
export function createPgx2ReactAdapter(React) {
  function usePgx2Document({ wasmSource, initialBytes, dpi = 96 } = {}) {
    const [session, setSession] = React.useState(null);
    const [state, setState] = React.useState(null);
    const [error, setError] = React.useState(null);

    React.useEffect(() => {
      let alive = true;
      let activeSession = null;
      loadPgx2Wasm(wasmSource)
        .then((mod) => {
          if (!alive) return;
          activeSession = mod.createSession();
          if (initialBytes) {
            activeSession.openBytes(initialBytes);
          } else {
            activeSession.createBlank();
          }
          setSession(activeSession);
          setState(activeSession.getState());
        })
        .catch((err) => {
          if (alive) setError(err);
        });
      return () => {
        alive = false;
        if (activeSession) activeSession.free();
      };
    }, [wasmSource]);

    const renderToCanvas = React.useCallback(
      (canvas, pageIndex = 0) => {
        if (!session || !canvas) return;
        const frame = session.renderPageRgbaZeroCopy(pageIndex, dpi);
        blitRgbaToCanvas2D(canvas, frame);
      },
      [session, dpi]
    );

    return { session, state, error, renderToCanvas };
  }

  function Pgx2CanvasViewer({ wasmSource, bytes, pageIndex = 0, dpi = 96, className = "" }) {
    const canvasRef = React.useRef(null);
    const { session, error, renderToCanvas } = usePgx2Document({
      wasmSource,
      initialBytes: bytes,
      dpi,
    });

    React.useEffect(() => {
      if (session && canvasRef.current) {
        renderToCanvas(canvasRef.current, pageIndex);
      }
    }, [session, pageIndex, renderToCanvas]);

    if (error) {
      return React.createElement("div", { className: `pgx2-error ${className}` }, String(error));
    }
    return React.createElement("canvas", {
      ref: canvasRef,
      className: `pgx2-canvas ${className}`,
      "data-pgx2-page": String(pageIndex),
    });
  }

  return { usePgx2Document, Pgx2CanvasViewer };
}
