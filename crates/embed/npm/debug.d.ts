export type { Options, Colors, Handle } from "../slim/langton_embed.js";
export { start } from "../slim/langton_embed.js";

/**
 * Full-page background with the interactive debug panel (`?debug`, Shift+I),
 * URL parameters and panic messages in the console. Creates its own canvas.
 */
export function start_langton_ant(): void;
