// Worker side of `start()` in start-worker.js: the slim embed on a transferred canvas.
import { ready, resize } from "./shim.js";
import init, { start } from "./langton_embed.js";

let canvas, handle;
const listen = ({ data: [op, ...args] }) => {
  if (op === "start") {
    let options, width, height;
    [canvas, options, width, height] = args;
    resize(canvas, width, height);
    handle = start(canvas, options);
  } else if (op === "resize") resize(canvas, ...args);
  else handle[op](...args);
};
ready(init, listen);
