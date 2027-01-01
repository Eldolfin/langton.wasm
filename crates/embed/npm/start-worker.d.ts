import type { Handle, Options } from "./langton_embed.js";

export type { Options, Colors, Handle } from "./langton_embed.js";

/**
 * Like `start()` of the default entry, with the simulation and the drawing in a
 * worker, so that the page stays smooth whatever the speed. Runs on the main
 * thread when the browser cannot do this. The canvas is handed to the worker
 * for good: `getContext()` on it throws, and it cannot be started again.
 */
export function start(canvas: HTMLCanvasElement, options?: Options | null): Handle;
