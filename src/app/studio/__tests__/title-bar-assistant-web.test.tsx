import { describe, expect, it, vi } from "vitest";

vi.mock("@/shared/api/web", () => ({ WEB: true }));

import { shouldShowTitleBar } from "../title-bar";

describe("assistant on the web build (spec 0026 AC-22, 0029 AC-37)", () => {
  // The assistant's only entry is the title bar button (and its shortcut,
  // which toggles a dock the web build never mounts), so no title bar
  // means no assistant.
  it("has no title bar, so no assistant button", () => {
    expect(shouldShowTitleBar()).toBe(false);
  });
});
