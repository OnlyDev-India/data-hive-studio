import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useAssistantChat } from "@/shared/store/assistant-chat";
import { MODEL_SEARCH_MIN, ModelPicker, matchModels } from "../chat-composer";

const many = Array.from({ length: 40 }, (_, i) => ({
  id: `model-${i}`,
  label: `Model ${i}`,
}));
const models = [
  { id: "gpt-4o-mini", label: "GPT-4o mini" },
  { id: "o3-mini-high", label: "Reasoning small" },
  { id: "gpt-4o", label: "GPT-4o" },
  ...many,
];

beforeAll(() => {
  // cmdk scrolls the highlighted item into view; jsdom has no layout.
  Element.prototype.scrollIntoView ??= () => {};
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as never;
});

beforeEach(() => {
  useAssistantChat.setState({ models, currentModel: "gpt-4o" });
});

// spec 0031 AC-15
describe("model match rule", () => {
  it("matches the label or the id anywhere, ignoring case", () => {
    expect(matchModels(models, "MINI").map((m) => m.id)).toEqual([
      "gpt-4o-mini",
      "o3-mini-high",
    ]);
    expect(matchModels(models, "reasoning").map((m) => m.id)).toEqual([
      "o3-mini-high",
    ]);
    expect(matchModels(models, "  ")).toHaveLength(models.length);
    expect(matchModels(models, "zzz")).toEqual([]);
  });
});

// spec 0031 AC-15, AC-16
describe("model search", () => {
  async function openMenu() {
    await userEvent.click(
      screen.getByRole("button", { name: "Model: GPT-4o" }),
    );
    return screen.findByRole("combobox", { name: "Find a model" });
  }

  it("opens with a focused search box past 8 models", async () => {
    render(<ModelPicker onPick={vi.fn()} disabled={false} />);
    const box = await openMenu();
    expect(box).toHaveFocus();
    expect(screen.getAllByRole("option")).toHaveLength(models.length);
  });

  it("filters, keeps the current model checked, and Enter picks the highlighted one", async () => {
    const onPick = vi.fn();
    render(<ModelPicker onPick={onPick} disabled={false} />);
    await openMenu();
    await userEvent.keyboard("4o");
    const shown = screen.getAllByRole("option");
    expect(shown.map((o) => o.textContent)).toEqual(["GPT-4o mini", "GPT-4o"]);
    expect(shown[1].querySelector("svg")).not.toHaveClass("invisible");
    expect(shown[0].querySelector("svg")).toHaveClass("invisible");
    await userEvent.keyboard("{ArrowDown}{Enter}");
    expect(onPick).toHaveBeenCalledTimes(1);
    expect(["gpt-4o-mini", "gpt-4o"]).toContain(onPick.mock.calls[0][0]);
  });

  it("Up and Down move through the matches", async () => {
    const onPick = vi.fn();
    render(<ModelPicker onPick={onPick} disabled={false} />);
    await openMenu();
    await userEvent.keyboard("mini");
    const [first, second] = screen.getAllByRole("option");
    const selected = () =>
      screen
        .getAllByRole("option")
        .findIndex((o) => o.getAttribute("aria-selected") === "true");
    const start = selected();
    await userEvent.keyboard("{ArrowDown}");
    expect(selected()).not.toBe(start);
    await userEvent.keyboard("{ArrowUp}");
    expect(selected()).toBe(start);
    expect([first, second]).toHaveLength(2);
  });

  it("shows No models match, Esc closes, and the text clears on open", async () => {
    render(<ModelPicker onPick={vi.fn()} disabled={false} />);
    await openMenu();
    await userEvent.keyboard("nonsense");
    expect(screen.getByText("No models match")).toBeTruthy();
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("combobox")).toBeNull();
    const box = await openMenu();
    expect(box).toHaveValue("");
  });

  it(`has no box with ${MODEL_SEARCH_MIN} models or fewer`, async () => {
    useAssistantChat.setState({ models: models.slice(0, 3) });
    render(<ModelPicker onPick={vi.fn()} disabled={false} />);
    await userEvent.click(
      screen.getByRole("button", { name: "Model: GPT-4o" }),
    );
    expect(await screen.findAllByRole("menuitemradio")).toHaveLength(3);
    expect(screen.queryByRole("combobox")).toBeNull();
  });
});
