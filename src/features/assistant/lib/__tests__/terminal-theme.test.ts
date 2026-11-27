import { describe, expect, it } from "vitest";
import { TERMINAL_TOKENS, terminalTheme } from "../terminal-theme";

describe("terminalTheme", () => {
  it("maps every terminal color to a theme token", () => {
    const seen: string[] = [];
    const theme = terminalTheme((token) => {
      seen.push(token);
      return token === "--primary" ? [10, 20, 30] : [1, 2, 3];
    });
    for (const key of Object.keys(TERMINAL_TOKENS))
      expect(theme[key as keyof typeof theme]).toBeDefined();
    expect(theme.cursor).toBe("rgb(10, 20, 30)");
    expect(theme.background).toBe("rgb(1, 2, 3)");
    expect(theme.selectionBackground).toBe("rgba(10, 20, 30, 0.3)");
    expect(seen.every((t) => t.startsWith("--"))).toBe(true);
    // The 16 ANSI colors plus background, text and cursor.
    expect(Object.keys(TERMINAL_TOKENS)).toHaveLength(20);
    // The sidebar's chrome, not the editor's background.
    expect(TERMINAL_TOKENS.background).toBe("--chrome");
  });

  it("leaves a token that doesn't resolve to xterm", () => {
    const theme = terminalTheme((t) =>
      t === "--foreground" ? [9, 9, 9] : null,
    );
    expect(theme.foreground).toBe("rgb(9, 9, 9)");
    expect(theme.background).toBeUndefined();
    expect(theme.selectionBackground).toBeUndefined();
  });
});
