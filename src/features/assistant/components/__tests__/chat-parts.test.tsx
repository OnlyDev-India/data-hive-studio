import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useAssistantChat, type ChatItem } from "@/shared/store/assistant-chat";
import { ContextMeter, ModelPicker, QueueStrip } from "../chat-composer";
import { Messages } from "../chat-panel";

describe("queue strip (spec 0029 AC-26)", () => {
  const items = [
    { id: "q1", text: "count the orders" },
    { id: "q2", text: "SELECT 1", label: "Fix with AI" },
  ];

  it("lists what waits and lets you edit or remove it", async () => {
    const user = userEvent.setup();
    const update = vi.fn();
    render(<QueueStrip items={items} paused={false} update={update} />);

    expect(
      screen.getByText("Sends when the agent finishes (2 waiting)"),
    ).toBeVisible();
    expect(screen.getAllByRole("listitem")).toHaveLength(2);
    expect(screen.queryByRole("button", { name: /send now/i })).toBeNull();

    await user.click(
      screen.getAllByRole("button", { name: "Remove queued message" })[0],
    );
    expect(update).toHaveBeenLastCalledWith("q1", { remove: true });

    await user.click(
      screen.getAllByRole("button", { name: "Edit queued message" })[0],
    );
    const input = screen.getByRole("textbox", { name: "Edit queued message" });
    await user.clear(input);
    await user.type(input, "count the paid orders{Enter}");
    expect(update).toHaveBeenLastCalledWith("q1", {
      text: "count the paid orders",
    });
  });

  it("offers Send now on each item once Stop paused it", async () => {
    const user = userEvent.setup();
    const update = vi.fn();
    render(<QueueStrip items={items} paused update={update} />);

    expect(screen.getByText(/Queue paused/)).toBeVisible();
    await user.click(screen.getAllByRole("button", { name: /send now/i })[1]);
    expect(update).toHaveBeenLastCalledWith("q2", { sendNow: true });
  });

  it("is hidden with nothing queued", () => {
    const { container } = render(
      <QueueStrip items={[]} paused={false} update={vi.fn()} />,
    );
    expect(container).toBeEmptyDOMElement();
  });
});

describe("context meter (spec 0029 AC-27)", () => {
  it("is hidden when no usage is reported", () => {
    const { container } = render(<ContextMeter usage={null} />);
    expect(container).toBeEmptyDOMElement();
  });

  it("shows used and total tokens, and the cost when reported", () => {
    render(
      <ContextMeter usage={{ used: 12_300, window: 200_000, cost: 0.0421 }} />,
    );
    expect(
      screen.getByRole("img", {
        name: "Context: 12.3k of 200k tokens used · $0.0421",
      }),
    ).toBeVisible();
  });

  it("shows only what was used when the window is unknown", () => {
    render(<ContextMeter usage={{ used: 800 }} />);
    expect(
      screen.getByRole("img", { name: "Context: 800 tokens used" }),
    ).toBeVisible();
  });
});

describe("model picker (spec 0029 AC-23)", () => {
  it("reads Agent default and is disabled when the agent reports no models", () => {
    useAssistantChat.setState({ models: [], currentModel: null });
    render(<ModelPicker onPick={vi.fn()} disabled={false} />);
    expect(
      screen.getByRole("button", { name: "Agent default" }),
    ).toBeDisabled();
  });

  it("names the current model when the agent reports some", () => {
    useAssistantChat.setState({
      models: [
        { id: "sonnet", label: "Sonnet" },
        { id: "opus", label: "Opus" },
      ],
      currentModel: "opus",
    });
    render(<ModelPicker onPick={vi.fn()} disabled={false} />);
    expect(screen.getByRole("button", { name: "Model: Opus" })).toBeEnabled();
  });
});

describe("message list (spec 0029 AC-20)", () => {
  const items: ChatItem[] = [
    { kind: "user", id: "u1", text: "how many orders?", at: 1 },
    { kind: "reply", id: "r1", text: "There are 42.", at: 2, done: true },
  ];

  /** jsdom has no layout: give the list a size and a working scrollTop. */
  function sized(el: HTMLElement) {
    let top = 0;
    Object.defineProperty(el, "scrollHeight", {
      configurable: true,
      value: 1000,
    });
    Object.defineProperty(el, "clientHeight", {
      configurable: true,
      value: 200,
    });
    Object.defineProperty(el, "scrollTop", {
      configurable: true,
      get: () => top,
      set: (v: number) => {
        top = v;
      },
    });
    return el;
  }

  beforeEach(() => {
    useAssistantChat.setState({ items, status: "ready" });
  });

  it("shows Jump to latest once you scroll up, and it takes you back", async () => {
    const user = userEvent.setup();
    render(<Messages onRetry={vi.fn()} />);
    const log = sized(
      screen.getByRole("log", { name: "Assistant conversation" }),
    );

    expect(
      screen.queryByRole("button", { name: /jump to latest/i }),
    ).toBeNull();
    log.scrollTop = 300;
    fireEvent.scroll(log);
    await user.click(screen.getByRole("button", { name: /jump to latest/i }));
    expect(log.scrollTop).toBe(1000);
    expect(
      screen.queryByRole("button", { name: /jump to latest/i }),
    ).toBeNull();
  });

  it("stays put while you read further up as new text arrives", () => {
    render(<Messages onRetry={vi.fn()} />);
    const log = sized(
      screen.getByRole("log", { name: "Assistant conversation" }),
    );
    log.scrollTop = 300;
    fireEvent.scroll(log);

    act(() => {
      useAssistantChat.setState({
        items: [
          ...items,
          { kind: "reply", id: "r2", text: "More.", at: 3, done: false },
        ],
      });
    });
    expect(log.scrollTop).toBe(300);
  });

  it("reads Working until a card waits on you", () => {
    useAssistantChat.setState({ status: "working" });
    const { rerender } = render(<Messages onRetry={vi.fn()} />);
    expect(screen.getByText("Working…")).toBeVisible();

    act(() => {
      useAssistantChat.setState({
        items: [
          ...items,
          {
            kind: "connect_card",
            id: "k1",
            card: {
              name: "prod",
              engine: "postgres",
              label: null,
              reason: "count orders",
            },
            state: "open",
          },
        ],
      });
    });
    rerender(<Messages onRetry={vi.fn()} />);
    expect(screen.getByText("Waiting for you")).toBeVisible();
  });
});
