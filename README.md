# Langton's ant

A parametrized langton's ant simulator written in rust for the browser.

I use this as part of my personal website which you can find at
[cv.eldolfin.top](https://cv.eldolfin.top)

## Try it

[![Demo screenshot](./assets/screenshot.png "Click to run the basic demo")](https://eldolfin.codeberg.page/langton.wasm/?alpha_retention=255&ant_color_brightness=1&ant_color_saturation=0&cell_border_size=1&cell_size=10&debug=&number_of_ants=1&start_x=0.5&start_y=0.5)

## Cool parameters examples

### Langton's ant
- [Many small ants](https://eldolfin.codeberg.page/langton.wasm/?animation=langton&alpha_retention=235&cell_size=5&final_speed=0.5&number_of_ants=400&speedup_frames=0&start_x=0.5&start_y=0.5)
- [3 trailing ants](https://eldolfin.codeberg.page/langton.wasm/?animation=langton&alpha_retention=255&final_speed=30&number_of_ants=3&speedup_frames=300&start_x=0.5&start_y=0.5&cell_size=4)
- [Angry ant](https://eldolfin.codeberg.page/langton.wasm/?animation=langton&alpha_retention=220&final_speed=200&number_of_ants=1&speedup_frames=0)
- [Flies](https://eldolfin.codeberg.page/langton.wasm/?animation=langton&alpha_retention=0&ant_color_brightness=0.3&ant_color_saturation=0&cell_border_size=0&cell_size=6&final_speed=1&number_of_ants=500&speedup_frames=120&start_x=0.5&start_y=0.5&common_cell_color=%23000000)
- [Chaos](https://eldolfin.codeberg.page/langton.wasm/?animation=langton&alpha_retention=255&final_speed=40&number_of_ants=300&speedup_frames=600&start_x=0.5&start_y=0.5) (epilepsy warning!)
- [Small grid](https://eldolfin.codeberg.page/langton.wasm/?animation=langton&alpha_retention=254&ant_color_brightness=0.65&ant_color_saturation=1&cell_border_size=0&cell_size=5&final_speed=25&number_of_ants=4&speedup_frames=1200&start_x=0.5&start_y=0.5&common_cell_color=%23E3E3E3)
- [1px grid benchmark](https://eldolfin.codeberg.page/langton.wasm/?alpha_retention=255&animation=langton&ant_color_brightness=0&ant_color_saturation=0.5&cell_border_size=0&cell_size=1&common_cell_color=%23FFFFFF&debug=&final_speed=5000000&number_of_ants=1&speedup_frames=0)

## npm package

`@codeberg/langton` (Codeberg registry, scope `@codeberg:registry=https://codeberg.org/api/packages/eldolfin/npm/`)
is built by `just build-pkg` into `target/pkg` (bundler target, ESM, TypeScript
declarations). See [CHANGELOG.md](./CHANGELOG.md).

```ts
import { start } from "@codeberg/langton";            // slim embed (handle API below), ~53 KB of WASM
const handle = start(canvas, { ants: 3 });

// Same `start()`, simulating and drawing in a worker ("Worker rendering" below):
import { start as startInWorker } from "@codeberg/langton/worker";

// The grid as a 3D relief in WebGL2 ("3D relief renderer" below); its own WASM, load it on demand:
const relief = await import("@codeberg/langton/relief");
const ants = relief.start(canvas, options) ?? start(canvas, options); // null: no hardware WebGL2

// Full build with the `?debug` panel and `start_langton_ant()`; load it on demand:
const { start_langton_ant } = await import("@codeberg/langton/debug");
```

The WASM is imported as an ES module, so the bundler needs WASM ESM support
(Vite: `vite-plugin-wasm`). The slim and debug builds are separate files: the
default entry never pulls the debug build into your bundle.

## Embedding on a page

`just build-embed` builds a slim Langton-only module into `crates/embed/pkg`
(`langton_embed.js` + `langton_embed_bg.wasm`). It draws on a canvas you own:

```js
import init, { start } from "./pkg/langton_embed.js";

await init();
const canvas = document.querySelector("#background"); // sized with CSS
const ants = start(canvas, { ants: 3, cellSize: 10, initialSteps: 2000 });

canvas.addEventListener("pointerdown", (e) => ants.spawnAnt(e.offsetX, e.offsetY));
document.querySelector("#pause").onclick = () => ants.pause();
document.querySelector("#play").onclick = () => ants.resume();
// When the canvas goes away (e.g. client-side navigation): ants.destroy();
```

### API

```ts
function start(canvas: HTMLCanvasElement, options?: {
  ants?: number;           // initial ants, default 2
  cellSize?: number;       // CSS px per cell, default 20 (1..255)
  cellBorder?: number;     // border px, default 1 (0 when cellSize <= 2 * cellBorder)
  alphaRetention?: number; // per-frame fade, 255 = no fade, default 251
  startX?: number;         // initial ants' position, 0..1 of the width, default 0.8
  startY?: number;         // 0..1 of the height, default 0.75
  finalSpeed?: number;     // steps per frame after the ramp-up, default 0.2
  speedupFrames?: number;  // ramp-up length in frames, default 1300
  easeInPower?: number;    // ramp-up curve, default 2.5
  initialSteps?: number;   // steps run synchronously before start() returns, default 0
  colors?: Colors;         // palette, default: the dark-grey look below
}): Handle;

// CSS colour strings for the first three (any syntax the browser parses),
// numbers in 0..1 for the last two. Every field is optional.
interface Colors {
  background?: string;     // default #1E1E1E; may be "transparent"
  cellOff?: string;        // cells an ant turned off, default = background
  border?: string;         // cell borders, default: inverse of each cell's colour
  antSaturation?: number;  // default 0.3
  antLightness?: number;   // default 0.7
}

interface Handle {
  pause(): void;
  resume(): void;
  destroy(): void;
  spawnAnt(x: number, y: number): void; // CSS px from the canvas's top-left corner
  antCount(): number;
  setMaxAnts(n: number): void;
  setColors(colors: Colors): void;      // omitted or invalid fields keep their value
  // One byte per cell, row-major, width*height bytes; non-zero turns the cell on.
  seed(bits: Uint8Array, width: number, height: number, cellX: number, cellY: number): void;
  gridSize(): { cols: number; rows: number }; // the grid, in cells
}
```

Behaviour:

- **Options**: missing, `null` or non-numeric fields take the default; numbers
  are clamped to a sane range. The background colour is `#1E1E1E`.
- **Host page**: `start()` does not read `location`, does not touch `history`,
  and changes nothing in the DOM except the canvas's `width`/`height`
  attributes (it sets no style, not even on the canvas). Position and size the
  canvas with CSS, without padding or border.
- **Size and devicePixelRatio**: the backing store follows the canvas's CSS
  size, one backing pixel per CSS pixel whatever the `devicePixelRatio`
  (cells are solid squares, a denser backing store would only cost memory).
  A `ResizeObserver` follows size changes without a restart: the grid, the
  ants and the pixels are kept where they still fit, new area gets the
  background colour.
- **Ants**: `ants` is the initial count. The maximum starts at
  `max(ants, 1000)`. `spawnAnt(x, y)` adds an ant in the cell under that point
  (it converts CSS to backing pixels itself); at the maximum it removes the
  **oldest** ant first. Points outside the canvas are ignored.
  `setMaxAnts(n)` removes the oldest ants beyond `n`; with `0` there are no
  ants and `spawnAnt` does nothing.
- **Colours**: `options.colors` sets the palette from the first frame,
  `setColors(colors)` changes it at any time (also while paused), without
  touching the simulation: the step count, the ants and which cells are set
  stay as they are. A colour string is normalised by a 2D canvas, so any CSS
  syntax works; a value the browser rejects (or that is not a string, or a
  `var()`) is ignored and keeps the current one. On `setColors` the canvas is
  cleared and every cell an ant has set is redrawn at once in the new palette
  (ants are recoloured by their hue): no haze of the old palette is left, the
  fade of old pixels is not kept. `background: "transparent"` (or any
  translucent colour) replaces the pixels instead of blending with them, and
  the per-frame fade (`alphaRetention`) then fades towards transparent, so the
  page shows through. For a dark page use e.g.
  `{ background: "#131210", border: "rgba(255,255,255,.12)", antSaturation: 1, antLightness: 0.6 }`.
- **Seeding**: `seed(bits, width, height, cellX, cellY)` turns on the cells
  of a bitmap whose top-left corner is cell (`cellX`, `cellY`) (row 0 is the
  top of the canvas). Zero bytes leave a cell alone (they never turn one off),
  cells outside the grid (including negative ones) are ignored, so is a cell
  that is already on, and a short array is read as far as it goes. Seeded cells
  are real state: drawn like the cells ants switch on (same colour, same
  fade), kept by resizes, and an ant stepping on one turns it off. They are
  drawn on the next frame, at once when paused. `gridSize()` gives the grid in
  cells to centre a bitmap (`cols` and `rows` follow the canvas size); after
  `destroy()` it is `{ cols: 0, rows: 0 }`.
- **Pause**: `pause()` cancels the pending animation frame, the canvas keeps
  its last frame; `resume()` continues where it stopped (the speed ramp-up
  does not restart). Both are idempotent. A hidden tab needs nothing: the browser stops
  animation frames, and an explicit `pause()` stays paused when the tab is
  shown again.
- **destroy()**: cancels the animation frame, disconnects the
  `ResizeObserver` and frees the simulation and its callbacks. The canvas
  element and its pixels are left as they are. Afterwards every method is a
  safe no-op and `antCount()` returns 0.
- **Several canvases**: every `start()` is independent. Two handles on the
  same canvas both draw on it; `destroy()` the old one first.
- A running animation keeps itself alive even if you drop the handle; a
  paused one whose handle is dropped is never freed, so `destroy()` it.

### Worker rendering

`@codeberg/langton/worker` (`crates/embed/pkg/start-worker.js` in the web build)
exports a `start()` with the same options and the same `Handle`, which runs the
simulation and the drawing in a worker on an `OffscreenCanvas`. Use it for high
speeds or many ants: the page stays smooth whatever the simulation costs. The
ants themselves do not get faster, and at the default speed it makes no visible
difference, so the main-thread `start()` stays the default. The differences:

- **Asynchronous**: `start()` returns at once and the first frame (with
  `initialSteps`) comes when the worker has loaded. Calls made before that are
  queued; `antCount()` and `gridSize()` answer immediately.
- **The canvas is handed over for good**: `getContext()` on it throws, and it
  cannot be started a second time, even after `destroy()` (`start()` throws).
  Use a new `<canvas>`. `drawImage(canvas, ...)` and `captureStream()` work.
- **destroy()** terminates the worker. Chromium and WebKit keep the last frame
  on the canvas, Firefox clears it.
- **Fallback**: without `transferControlToOffscreen`, when the worker cannot be
  loaded or draw, or when the canvas already has a context, it runs on the main
  thread (the default entry is loaded on demand).

The worker loads the same WASM file as the default entry (emitted once by the
bundler). It is a module worker
(`new Worker(new URL("./worker.js", import.meta.url), { type: "module" })`,
which Vite and webpack 5 bundle); a CSP must allow it (`worker-src`).

`start_langton_ant()` of the debug build works that way too: only the panel
runs on the page.

### Legacy full-page background

`start_langton_ant()` (full-page background, creates its own canvas) is still
exported. `just build-embed-debug` builds the same module with the interactive
`?debug` panel for `start_langton_ant()` into `crates/embed/pkg-debug`: call
`init()` of `langton_embed.js`, then `start_langton_ant()` of `debug.js`.

## 3D relief renderer (proof of concept)

`just build-relief` builds a second, separate module into `crates/relief/pkg`
(`langton_relief.js` + `langton_relief_bg.wasm`, about 44 KB + 9.5 KB): the
same ant grid seen at a slight angle, where a cell rises a little each time an
ant visits it. WebGL2 through `web-sys`, no 3D library, one instanced draw
call. The slim embed does not contain it: a host loads it on demand, and falls
back to the 2D embed when `start()` returns `null`. Demo: `crates/relief/index.html`
(serve `crates/`, open `/relief/`). In the npm package it is the entry
`@codeberg/langton/relief` (no `default()` to call there: the bundler loads the WASM).

```js
const relief = await import("./relief/pkg/langton_relief.js");
await relief.default();
// null: no (hardware) WebGL2, the canvas is untouched; use the 2D embed on it
const ants = relief.start(canvas, options) ?? start(canvas, options);
```

`start(canvas, options)` takes the options of the 2D embed and returns the
same `Handle`, or `null`. It runs the same simulation; only the drawing
differs. Extra options:

```ts
{
  tilt?: number;        // camera tilt from the top-down view, in degrees, default 30 (0..75)
  perspective?: number; // camera distance in CSS px (as in CSS), default 1600, at least
                        // the canvas's height; 0 = no perspective
  relief?: number;      // height, in cells, of a cell visited 40 times or more, default 3 (0..8)
  colors?: {
    shade?: string;     // what the faces turned away from the light take; its alpha is how much
    light?: string;     // what a cell takes as it rises; its alpha is how much at full height
  };
}
```

- **Camera**: fixed, no motion. The grid's top row lies along the canvas's top
  edge at `cellSize` px per cell (the 2D grid's columns), and the grid is tilted
  away around that edge, so the rows nearer the bottom are closer and larger.
  Anchoring at the top keeps the cells in place when the height changes (mobile
  URL bar). `gridSize().rows` counts the rows of the tilted grid, a few of them
  below the bottom edge.
- **Height**: `relief * t * (2 - t)` with `t = min(visits, 40) / 40`: every
  visit (and `seed`) raises the cell a little, less and less, and the step is
  reached over 30 frames. Heights only grow.
- **Colours**: a visited cell has the colour the 2D renderer gives it (the
  ant's, or `cellOff`), fading to the background at the 2D rate
  (`alphaRetention`, down to the same floor). `cellOff` defaults to the
  background. `border` is a line on the cell's top (none by default; its alpha
  is how strong). Defaults for `shade` and `light`: black at 18% and white at
  80% on a light background, black at 38% and white at 10% on a dark one; with
  a translucent background the border colour tells the theme (dark lines: light
  page), else dark is assumed. `setColors` recolours every cell at once and
  keeps heights and fades.
- **Pixels**: the backing store is `devicePixelRatio` (at most 2) backing
  pixels per CSS pixel, antialiased. `spawnAnt(x, y)` puts the ant on the cell
  of the ground under that point; `startX`/`startY` are fractions of the canvas.
- **Fallback**: `start()` returns `null`, before touching anything, when the
  canvas cannot give a WebGL2 context (no WebGL2, or the canvas already has
  another context) or would only give a software-rendered one
  (`failIfMajorPerformanceCaveat`: a few frames per second on a full page).
  Once `start()` has returned a handle the canvas is a WebGL canvas for good.
  A lost WebGL context is not restored (the animation stops drawing).
