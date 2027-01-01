// `start()` with the simulation and the drawing in a worker. Same handle as the
// main-thread `start()`; falls back to it when the browser cannot do this.
import { connect } from "./connect.js";

const used = new WeakSet(); // canvases handed to a worker: it is for good
const number = (v, fallback) => (v == null || Number.isNaN(+v) ? fallback : +v);
const clamp = (v, min, max) => Math.min(Math.max(v, min), max);

// Plain, cloneable copies; colours the browser rejects are dropped like in `start()`.
function plainColors(colors) {
  const out = {};
  for (const key of ["background", "cellOff", "border"]) {
    const v = colors?.[key];
    if (typeof v === "string" && CSS.supports("color", v)) out[key] = v;
  }
  for (const key of ["antSaturation", "antLightness"]) out[key] = number(colors?.[key]);
  return out;
}
function plainOptions(options) {
  const out = {};
  for (const key in options) if (key !== "colors") out[key] = number(options[key]);
  out.colors = plainColors(options?.colors);
  return out;
}

export function start(canvas, options) {
  if (used.has(canvas)) throw new Error("This canvas was already handed to a worker: use a new one");
  const opts = plainOptions(options);
  // The worker answers asynchronously, `antCount()` and `gridSize()` do not:
  // ants only change through the handle, so the same rules are applied here.
  let ants = Math.trunc(clamp(opts.ants ?? 2, 0, 1e5));
  let maxAnts = Math.max(ants, 1000);
  const cellSize = Math.trunc(clamp(opts.cellSize ?? 20, 1, 255));
  let width, height;
  const measure = () => {
    width = canvas.clientWidth;
    height = canvas.clientHeight;
  };
  const cells = (px) => Math.ceil(Math.max(px, 1) / cellSize);
  measure();

  let destroyed = false;
  let observer, terminate;
  let queue = [];
  let send = (...message) => queue.push(message);
  const run = (deliver) => {
    send = deliver;
    for (const message of queue) send(...message);
    queue = null;
  };

  connect(() => new Worker(new URL("./worker.js", import.meta.url), { type: "module" }))
    .then((worker) => {
      terminate = () => worker.terminate();
      if (destroyed) return terminate();
      let offscreen;
      try {
        offscreen = canvas.transferControlToOffscreen();
      } catch (error) {
        terminate(); // e.g. the host already has a context on this canvas
        throw error;
      }
      used.add(canvas);
      measure();
      worker.postMessage(["start", offscreen, opts, width, height], [offscreen]);
      run((...message) => worker.postMessage(message));
      observer = new ResizeObserver(() => {
        measure();
        send("resize", width, height);
      });
      observer.observe(canvas);
    })
    .catch(async () => {
      if (destroyed) return;
      const module = await import("./langton_embed.js");
      await module.default?.(); // the npm build has no init function
      if (destroyed) return;
      const handle = module.start(canvas, opts);
      terminate = () => handle.destroy();
      run((op, ...args) => handle[op](...args));
      // `gridSize()` follows the canvas here too.
      observer = new ResizeObserver(measure);
      observer.observe(canvas);
    });

  const call = (...message) => void (destroyed || send(...message));
  return {
    pause: () => call("pause"),
    resume: () => call("resume"),
    destroy() {
      if (destroyed) return;
      destroyed = true;
      observer?.disconnect();
      terminate?.();
      ants = 0;
    },
    spawnAnt(x, y) {
      if (destroyed || !(x >= 0 && y >= 0 && x / cellSize < cells(width) && y / cellSize < cells(height))) return;
      ants = Math.min(ants + 1, maxAnts);
      call("spawnAnt", +x, +y);
    },
    antCount: () => ants,
    setMaxAnts(n) {
      if (destroyed) return;
      maxAnts = Math.trunc(Math.max(number(n, 0), 0));
      ants = Math.min(ants, maxAnts);
      call("setMaxAnts", maxAnts);
    },
    setColors: (colors) => call("setColors", plainColors(colors)),
    seed: (bits, w, h, x, y) => call("seed", bits.slice(0), +w, +h, +x, +y),
    gridSize: () => (destroyed ? { cols: 0, rows: 0 } : { cols: cells(width), rows: cells(height) }),
  };
}
