import type { Colors, Handle, Options } from "../slim/langton_embed.js";

export type { Handle } from "../slim/langton_embed.js";

/** The palette of the default entry, plus the relief's two lighting colours. */
export interface ReliefColors extends Colors {
  /** What the faces turned away from the light take; its alpha is how much. */
  shade?: string;
  /** What a cell takes as it rises; its alpha is how much at full height. */
  light?: string;
}

/** The options of the default entry, plus the relief's camera. */
export interface ReliefOptions extends Omit<Options, "colors"> {
  /** Camera tilt from the top-down view, in degrees, default 30 (0..75). */
  tilt?: number;
  /** Camera distance in CSS px, default 1600, at least the canvas's height; 0 = no perspective. */
  perspective?: number;
  /** Height, in cells, of a cell visited 40 times or more, default 3 (0..8). */
  relief?: number;
  colors?: ReliefColors;
}

/** The default entry's handle; `setColors` also takes `shade` and `light`. */
export interface ReliefHandle extends Handle {
  setColors(colors: ReliefColors): void;
}

/**
 * The ant grid as a 3D relief (WebGL2): a cell rises a little each time an ant
 * visits it. Returns `null`, before touching the canvas, when it cannot give a
 * hardware WebGL2 context: start the default entry on it then.
 */
export function start(canvas: HTMLCanvasElement, options?: ReliefOptions | null): ReliefHandle | null;
