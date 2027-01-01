// Entry of the debug build: `start_langton_ant()` keeps the panel on the page and
// runs the animation in a worker, or everything on the page when that fails.
import { connect } from "./connect.js";
import * as embed from "./langton_embed.js";

export const start = embed.start;

export function start_langton_ant() {
  connect(() => new Worker(new URL("./panel-worker.js", import.meta.url), { type: "module" })).then(
    (worker) => {
      let steps = 0;
      worker.onmessage = (e) => {
        steps = e.data;
      };
      embed.start_panel({
        start(canvas, ...rest) {
          const offscreen = canvas?.transferControlToOffscreen();
          steps = 0;
          worker.postMessage(["start", offscreen, ...rest], offscreen ? [offscreen] : []);
        },
        set: (params) => worker.postMessage(["set", params]),
        clear: () => worker.postMessage(["clear"]),
        steps: () => steps,
      });
    },
    () => embed.start_langton_ant(),
  );
}
