/**
 * React adapter for pgx2-wasm (zero build-time JSX dependency;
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
    const initialBytesRef = React.useRef(initialBytes);
    initialBytesRef.current = initialBytes;

    React.useEffect(() => {
      let alive = true;
      let activeSession = null;
      loadPgx2Wasm(wasmSource)
        .then((mod) => {
          if (!alive) return;
          activeSession = mod.createSession();
          if (initialBytesRef.current) {
            activeSession.openBytes(initialBytesRef.current);
          } else {
            activeSession.createBlank();
          }
          setSession(activeSession);
          setState(activeSession.getState());
          setError(null);
        })
        .catch((err) => {
          if (alive) setError(err);
        });
      return () => {
        alive = false;
        if (activeSession) activeSession.free();
      };
    }, [wasmSource]);

    React.useEffect(() => {
      if (!session) return;
      try {
        if (initialBytes) {
          session.openBytes(initialBytes);
        } else {
          session.createBlank();
        }
        setState(session.getState());
        setError(null);
      } catch (err) {
        setError(err);
      }
    }, [session, initialBytes]);

    const renderToCanvas = React.useCallback(
      (canvas, pageIndex = 0, targetDpi = dpi) => {
        if (!session || !canvas) return;
        const frame =
          typeof session.renderPageRgbaExactDpiZeroCopy === "function"
            ? session.renderPageRgbaExactDpiZeroCopy(pageIndex, targetDpi)
            : session.renderPageRgbaZeroCopy(pageIndex, targetDpi);
        blitRgbaToCanvas2D(canvas, frame);
      },
      [session, dpi]
    );

    return { session, state, error, renderToCanvas };
  }

  function Pgx2CanvasViewer({ wasmSource, bytes, pageIndex = 0, dpi = 96, className = "" }) {
    const canvasRef = React.useRef(null);
    const { session, state, error, renderToCanvas } = usePgx2Document({
      wasmSource,
      initialBytes: bytes,
      dpi,
    });

    React.useEffect(() => {
      if (session && canvasRef.current) {
        renderToCanvas(canvasRef.current, pageIndex, dpi);
      }
    }, [session, state, pageIndex, dpi, renderToCanvas]);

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
