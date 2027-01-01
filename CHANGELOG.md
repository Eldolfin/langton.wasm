# Changelog

## 0.4.0

- New entry `@codeberg/langton/relief`: the same ant grid as a 3D relief in
  WebGL2, seen at a slight angle, where a cell rises a little each time an ant
  visits it. `start()` takes the default entry's options (plus `tilt`,
  `perspective`, `relief`, `colors.shade`, `colors.light`) and returns the same
  handle, or `null` when the canvas has no hardware WebGL2 context to give:
  start the default entry on it then. A separate WASM (about 44 KB), meant to
  be loaded on demand. See "3D relief renderer" in the README.
- The other entries are unchanged.

## 0.3.0

- New entry `@codeberg/langton/worker`: `start()` with the same options and
  handle, simulating and drawing in a worker (`OffscreenCanvas`), with a
  fallback to the main thread. The page stays smooth at any speed. See
  "Worker rendering" in the README for the differences.
- `@codeberg/langton/debug`: `start_langton_ant()` runs the animation in a
  worker too, the panel stays on the page. Same API and same DOM; the panel and
  the canvas now appear once the worker has loaded instead of synchronously,
  and the step counter is updated about 10 times per second.
- The default entry is unchanged.

## 0.2.0

The npm package `@codeberg/langton` now ships the slim embed by default.

### Breaking changes for 0.1.x users

- The default entry `@codeberg/langton` is the slim, Langton-only embed
  (about 53 KB of WASM) with the handle API below. It no longer contains the
  debug panel, the URL parameters or the other animations.
- `start_langton_ant()` is still exported by the default entry (full-page
  background, no debug panel). For the interactive debug panel (`?debug`) and
  URL parameters, import `@codeberg/langton/debug`, whose `start_langton_ant()`
  behaves like the 0.1.x one.
- The package has an `exports` map: deep imports such as
  `@codeberg/langton/langton_bg.wasm` no longer resolve.

### API

```ts
// import { start } from "@codeberg/langton"
function start(canvas: HTMLCanvasElement, options?: Options | null): Handle;
function start_langton_ant(): void;

interface Options {
  ants?: number; cellSize?: number; cellBorder?: number; alphaRetention?: number;
  startX?: number; startY?: number; finalSpeed?: number; speedupFrames?: number;
  easeInPower?: number; initialSteps?: number; colors?: Colors;
}
interface Colors {
  background?: string; cellOff?: string; border?: string;
  antSaturation?: number; antLightness?: number;
}
interface Handle {
  pause(): void; resume(): void; destroy(): void;
  spawnAnt(x: number, y: number): void;
  antCount(): number; setMaxAnts(n: number): void;
  setColors(colors: Colors): void;
  seed(bits: Uint8Array, width: number, height: number, cellX: number, cellY: number): void;
  gridSize(): { cols: number; rows: number };
}

// import { start_langton_ant, start } from "@codeberg/langton/debug"
function start_langton_ant(): void; // with the debug panel
```

See the README for the semantics of each option and method.

### Packaging

- Bundler target, ESM, with TypeScript declarations. The WASM is loaded with
  the bundler's WASM ESM integration (e.g. `vite-plugin-wasm` in Vite).
- The two builds are separate files (`slim/`, `debug/`): importing the default
  entry never pulls the debug build into your bundle.
- `just build-pkg` builds `target/pkg`; `just publish-pkg` publishes it.
