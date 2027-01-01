/** Options of `start()`. Every field is optional; missing or invalid ones take the default. */
export interface Options {
  /** Initial ants, default 2. */
  ants?: number;
  /** CSS px per cell, default 20 (1..255). */
  cellSize?: number;
  /** Border px, default 1 (0 when `cellSize <= 2 * cellBorder`). */
  cellBorder?: number;
  /** Per-frame fade, 255 = no fade, default 251. */
  alphaRetention?: number;
  /** Initial ants' position, 0..1 of the width, default 0.8. */
  startX?: number;
  /** Initial ants' position, 0..1 of the height, default 0.75. */
  startY?: number;
  /** Steps per frame after the ramp-up, default 0.2. */
  finalSpeed?: number;
  /** Ramp-up length in frames, default 1300. */
  speedupFrames?: number;
  /** Ramp-up curve, default 2.5. */
  easeInPower?: number;
  /** Steps run synchronously before `start()` returns, default 0. */
  initialSteps?: number;
  /** Palette, default: the dark-grey look (`#1E1E1E`). */
  colors?: Colors;
}

/**
 * Palette. Colours are CSS colour strings (any syntax the browser parses);
 * a value the browser rejects is ignored. Every field is optional.
 */
export interface Colors {
  /** Default `#1E1E1E`; may be `"transparent"`. */
  background?: string;
  /** Cells an ant turned off, default = `background`. */
  cellOff?: string;
  /** Cell borders, default: the inverse of each cell's colour. */
  border?: string;
  /** 0..1, default 0.3. */
  antSaturation?: number;
  /** 0..1, default 0.7. */
  antLightness?: number;
}

export interface Handle {
  pause(): void;
  resume(): void;
  /** Stops the animation and frees it; afterwards every method is a no-op. */
  destroy(): void;
  /** `x`, `y` in CSS px from the canvas's top-left corner. */
  spawnAnt(x: number, y: number): void;
  antCount(): number;
  setMaxAnts(n: number): void;
  /** Omitted or invalid fields keep their value. */
  setColors(colors: Colors): void;
  /**
   * `bits` holds one byte per cell, row-major, `width * height` bytes;
   * non-zero turns the cell on. The bitmap's top-left corner is cell (`cellX`, `cellY`).
   */
  seed(bits: Uint8Array, width: number, height: number, cellX: number, cellY: number): void;
  /** The grid, in cells. */
  gridSize(): { cols: number; rows: number };
}

/** Starts the animation on a canvas you own (size it with CSS). */
export function start(canvas: HTMLCanvasElement, options?: Options | null): Handle;

/** Full-page background on a canvas it creates itself (0.1.x API). */
export function start_langton_ant(): void;
