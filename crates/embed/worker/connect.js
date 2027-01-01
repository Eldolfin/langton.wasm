// The page owns the reference to the WASM: if the worker had one too, bundlers
// would emit (and visitors download) the file twice, under two names.
const wasm = new URL("./langton_embed_bg.wasm", import.meta.url);

/** Resolves when the worker can draw, rejects when it cannot (see `ready()` in shim.js). */
export function connect(createWorker) {
  return new Promise((resolve, reject) => {
    if (!HTMLCanvasElement.prototype.transferControlToOffscreen) throw new Error("no OffscreenCanvas");
    const worker = createWorker();
    const settle = (ok) => {
      worker.onmessage = worker.onerror = null;
      if (ok) return resolve(worker);
      worker.terminate();
      reject(new Error("worker not usable"));
    };
    worker.onmessage = (e) => settle(e.data);
    worker.onerror = () => settle(false);
    worker.postMessage(wasm.href);
  });
}
