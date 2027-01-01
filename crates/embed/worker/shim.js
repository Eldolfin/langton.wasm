// What the WASM glue expects from a page and a worker does not have. The glue
// only duck-types its canvas, so the same WASM draws on an OffscreenCanvas given
// `clientWidth/clientHeight` and these globals. Colours are validated by the
// page (`CSS.supports` does not exist in workers).
let resized;
self.ResizeObserver = class {
  constructor(callback) {
    resized = callback;
  }
  observe() {}
  disconnect() {
    resized = undefined;
  }
};
self.CSS ??= { supports: () => true };
self.document ??= { createElement: () => new OffscreenCanvas(1, 1) };

/** Follow the page's canvas: its CSS size, as a ResizeObserver would report it. */
export function resize(canvas, width, height) {
  canvas.clientWidth = width;
  canvas.clientHeight = height;
  resized?.();
}

/**
 * Load the WASM from the URL in the first message, then listen to `onmessage` and tell the page whether this worker can draw (the page only
 * hands its canvas over after that, so it can still fall back to the main thread).
 */
export async function ready(init, listen) {
  const { data: url } = await new Promise((resolve) => {
    self.onmessage = resolve;
  });
  self.onmessage = listen;
  let ok = false;
  try {
    ok = !!self.requestAnimationFrame && !!new OffscreenCanvas(1, 1).getContext("2d");
    if (ok) await init({ module_or_path: url });
  } catch (error) {
    ok = false;
    console.warn("[langton] worker not usable, using the main thread", error);
  }
  postMessage(ok);
}
