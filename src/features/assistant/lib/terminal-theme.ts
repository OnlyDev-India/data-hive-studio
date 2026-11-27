import type { ITheme } from "@xterm/xterm";

// The agent terminal's colors from the app's theme tokens (spec 0027 AC-5).
// xterm.js needs concrete colors and the tokens are oklch, so each one is
// resolved through the browser to rgb.

/** The token behind each terminal color. The background is the side
 *  panels' chrome, as in the sidebar, not the editor's. ANSI black and white map to the
 *  muted and main text colors, so both stay readable in light and dark. */
export const TERMINAL_TOKENS = {
  background: "--chrome",
  foreground: "--foreground",
  cursor: "--primary",
  cursorAccent: "--chrome",
  black: "--muted-foreground",
  red: "--destructive",
  green: "--success",
  yellow: "--warning",
  blue: "--info",
  magenta: "--obj-routine",
  cyan: "--obj-relation",
  white: "--foreground",
  brightBlack: "--muted-foreground",
  brightRed: "--destructive",
  brightGreen: "--success",
  brightYellow: "--warning",
  brightBlue: "--info",
  brightMagenta: "--obj-routine",
  brightCyan: "--obj-relation",
  brightWhite: "--foreground",
} as const satisfies Partial<Record<keyof ITheme, string>>;

/** The selection is the primary color at 30%, as in the editor. */
const SELECTION_TOKEN = "--primary";
const SELECTION_ALPHA = 0.3;

export type RgbOf = (token: string) => [number, number, number] | null;

/** Builds the theme from `rgbOf`, which resolves a token to its color.
 *  Pure, for tests. A token that doesn't resolve is left to xterm. */
export function terminalTheme(rgbOf: RgbOf): ITheme {
  const theme: ITheme = {};
  const css = (c: [number, number, number]) => `rgb(${c.join(", ")})`;
  for (const [key, token] of Object.entries(TERMINAL_TOKENS)) {
    const c = rgbOf(token);
    if (c) theme[key as keyof typeof TERMINAL_TOKENS] = css(c);
  }
  const sel = rgbOf(SELECTION_TOKEN);
  if (sel)
    theme.selectionBackground = `rgba(${sel.join(", ")}, ${SELECTION_ALPHA})`;
  return theme;
}

/** Resolves tokens on `el` by painting one pixel, which works for any
 *  color syntax the browser knows (oklch included). */
export function domRgbOf(el: Element): RgbOf {
  const style = getComputedStyle(el);
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = 1;
  const ctx = canvas.getContext("2d", { willReadFrequently: true });
  return (token) => {
    const value = style.getPropertyValue(token).trim();
    if (!value || !ctx) return null;
    ctx.clearRect(0, 0, 1, 1);
    ctx.fillStyle = value;
    ctx.fillRect(0, 0, 1, 1);
    const [r, g, b, a] = ctx.getImageData(0, 0, 1, 1).data;
    return a === 0 ? null : [r, g, b];
  };
}

/** The app's mono font stack, for the terminal. */
export function monoFont(el: Element): string {
  return (
    getComputedStyle(el).getPropertyValue("--font-mono").trim() || "monospace"
  );
}
