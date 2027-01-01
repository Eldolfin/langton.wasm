// Worker side of the debug panel (debug.js): a simulation driven by parameter values.
import { ready } from "./shim.js";
import init, { PanelSim } from "./langton_embed.js";

let canvas, sim;
let sent = 0;
const listen = ({ data: [op, ...args] }) => {
  if (op === "start") {
    // First run (with the canvas) and every restart.
    const [offscreen, ...rest] = args;
    canvas = offscreen ?? canvas;
    if (sim) sim.free();
    else requestAnimationFrame(frame);
    sim = new PanelSim(canvas, ...rest);
  } else sim[op](...args);
};
function frame(now) {
  const steps = sim.frame();
  // The counter is for humans: a few updates per second are enough.
  if (now - sent > 100) {
    sent = now;
    postMessage(steps);
  }
  requestAnimationFrame(frame);
}
ready(init, listen);
