import { describe, it, expect, beforeEach, vi } from "vitest";

// `IS_MAC` is read once when title-bar.tsx loads, so the user agent has to
// say "Mac" before the import below runs.
vi.hoisted(() => {
  Object.defineProperty(window.navigator, "userAgent", {
    value: "Mozilla/5.0 (Macintosh; Intel Mac OS X 14_0)",
    configurable: true,
  });
});
vi.mock("@/shared/api/web", () => ({ WEB: false }));
vi.mock("@/shared/api/workspace-state", () => ({
  saveWorkspaceState: vi.fn().mockResolvedValue(undefined),
}));
vi.mock("@tauri-apps/plugin-updater", () => ({ check: vi.fn() }));
vi.mock("@/shared/api/updater", () => ({
  updaterDownload: vi.fn(),
  updaterInstallAndRestart: vi.fn(),
}));

import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useStudioStore } from "@/shared/store";
import { ASSISTANT_WIDTH } from "@/shared/store/assistant-chat";
import { TitleBar } from "../title-bar";

// The store's static type hides zustand's `persist` helpers.
const persistApi = () =>
  (useStudioStore as unknown as { persist: { rehydrate(): Promise<void> } })
    .persist;

function stored(): { assistantOpen?: boolean; assistantWidth?: number } {
  return (
    JSON.parse(localStorage.getItem("dh-studio-store") ?? "{}").state ?? {}
  );
}

beforeEach(() => {
  localStorage.clear();
  useStudioStore.setState({
    assistantOpen: false,
    assistantWidth: ASSISTANT_WIDTH.default,
    updateInfo: null,
    open: [],
    view: "home",
  });
});

describe("assistant title bar button (spec 0029 AC-1)", () => {
  it("shows on the right of the bar with its shortcut and toggles the panel", async () => {
    const user = userEvent.setup();
    render(<TitleBar />);

    const button = screen.getByRole("button", { name: "Show the assistant" });
    expect(button).toHaveAttribute("aria-pressed", "false");
    expect(button.title).toBe("Show the assistant (⌘⌥B)");

    await user.click(button);
    expect(useStudioStore.getState().assistantOpen).toBe(true);
    const shown = screen.getByRole("button", { name: "Hide the assistant" });
    expect(shown).toHaveAttribute("aria-pressed", "true");

    await user.click(shown);
    expect(useStudioStore.getState().assistantOpen).toBe(false);
  });

  it("works on the home screen with no connection open", async () => {
    const user = userEvent.setup();
    render(<TitleBar />);
    await user.click(
      screen.getByRole("button", { name: "Show the assistant" }),
    );
    expect(useStudioStore.getState().assistantOpen).toBe(true);
  });
});

describe("assistant panel state across restarts (spec 0029 AC-1)", () => {
  it("keeps the open state and width, held between 300 and 720 px", () => {
    const s = useStudioStore.getState();
    s.setAssistantOpen(true);
    s.setAssistantWidth(520);
    expect(stored()).toMatchObject({
      assistantOpen: true,
      assistantWidth: 520,
    });

    s.setAssistantWidth(100);
    expect(useStudioStore.getState().assistantWidth).toBe(300);
    s.setAssistantWidth(5000);
    expect(useStudioStore.getState().assistantWidth).toBe(720);
  });

  it("clamps a width edited by hand when it loads", async () => {
    localStorage.setItem(
      "dh-studio-store",
      JSON.stringify({
        state: { assistantOpen: true, assistantWidth: 5000 },
        version: 0,
      }),
    );
    await persistApi().rehydrate();
    expect(useStudioStore.getState().assistantOpen).toBe(true);
    expect(useStudioStore.getState().assistantWidth).toBe(720);
  });
});
