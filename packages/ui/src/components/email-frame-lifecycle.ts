export interface FrameMeasurementOptions {
  getDocument: () => Document | null;
  measure: () => void;
  requestFrame?: (callback: FrameRequestCallback) => number;
  cancelFrame?: (handle: number) => void;
  createResizeObserver?: (callback: ResizeObserverCallback) => ResizeObserver;
}

export function startFrameDocumentMeasurement(options: FrameMeasurementOptions) {
  const requestFrame = options.requestFrame ?? requestAnimationFrame;
  const cancelFrame = options.cancelFrame ?? cancelAnimationFrame;
  const createResizeObserver =
    options.createResizeObserver ?? ((callback: ResizeObserverCallback) => new ResizeObserver(callback));
  let stopped = false;
  let frameHandle: number | null = null;
  let resizeObserver: ResizeObserver | null = null;

  const attachWhenReady: FrameRequestCallback = () => {
    frameHandle = null;
    if (stopped) {
      return;
    }

    const frameDocument = options.getDocument();
    const body = frameDocument?.body;
    if (!frameDocument?.documentElement || !body || body.childNodes.length === 0) {
      frameHandle = requestFrame(attachWhenReady);
      return;
    }

    // `iframe.onload` waits for remote images. The srcdoc DOM and its initial
    // layout are available much earlier, which is enough to unlock the outer
    // reader's scroll range immediately.
    options.measure();
    resizeObserver = createResizeObserver(() => {
      if (!stopped) {
        options.measure();
      }
    });
    resizeObserver.observe(frameDocument.documentElement);
    resizeObserver.observe(body);
  };

  frameHandle = requestFrame(attachWhenReady);

  return () => {
    stopped = true;
    if (frameHandle !== null) {
      cancelFrame(frameHandle);
    }
    resizeObserver?.disconnect();
  };
}
