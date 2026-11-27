import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useAssistantChat } from "@/shared/store/assistant-chat";
import type { MentionObject } from "../../lib/composer";
import { Composer, type ComposerActions } from "../chat-composer";

const OBJECTS: MentionObject[] = [
  {
    connection: "Shop",
    chip: { conn_id: "c1", kind: "table", schema: "public", name: "orders" },
  },
  {
    connection: "Shop",
    chip: { conn_id: "c1", kind: "view", schema: "public", name: "order_totals" },
  },
  {
    connection: "Logs",
    chip: { conn_id: "c2", kind: "collection", database: "app", name: "order_events" },
  },
  {
    connection: "Logs",
    chip: { conn_id: "c2", kind: "collection", database: "app", name: "sessions" },
  },
];

vi.mock("../../lib/composer", async (orig) => ({
  ...(await orig<typeof import("../../lib/composer")>()),
  loadMentionObjects: vi.fn(async () => OBJECTS),
}));

function actions(): ComposerActions {
  return {
    send: vi.fn(async () => true),
    stop: vi.fn(),
    newChat: vi.fn(),
    setModel: vi.fn(),
    updateQueued: vi.fn(),
  };
}

describe("@ menu (spec 0029 AC-25)", () => {
  beforeEach(() => {
    Element.prototype.scrollIntoView = vi.fn();
    useAssistantChat.setState({
      status: "ready",
      draft: "",
      chips: [],
      queue: [],
      usage: null,
      models: [],
      currentModel: null,
    });
  });

  it("lists objects from every connection, grouped and filtered as you type", async () => {
    render(<Composer actions={actions()} />);
    await userEvent.type(screen.getByRole("combobox"), "@order");
    const menu = await screen.findByRole("listbox");
    expect(await within(menu).findByText("orders")).toBeInTheDocument();
    expect(within(menu).getByText("order_totals")).toBeInTheDocument();
    expect(within(menu).getByText("order_events")).toBeInTheDocument();
    expect(within(menu).queryByText("sessions")).not.toBeInTheDocument();
    expect(within(menu).getByText("Shop")).toBeInTheDocument();
    expect(within(menu).getByText("Logs")).toBeInTheDocument();
  });

  it("picks with the arrow keys and Enter, adding a chip and dropping the @ text", async () => {
    render(<Composer actions={actions()} />);
    const box = screen.getByRole("combobox");
    await userEvent.type(box, "count @order");
    await within(await screen.findByRole("listbox")).findByText("orders");
    await userEvent.keyboard("{ArrowDown}{Enter}");
    expect(useAssistantChat.getState().chips).toEqual([OBJECTS[1].chip]);
    expect(useAssistantChat.getState().draft).toBe("count ");
    const chips = screen.getByRole("list", { name: "Attached objects" });
    expect(within(chips).getByText("order_totals")).toBeInTheDocument();
  });

  it("leaves out objects already attached, and Remove drops the chip", async () => {
    useAssistantChat.setState({ chips: [OBJECTS[0].chip] });
    render(<Composer actions={actions()} />);
    await userEvent.type(screen.getByRole("combobox"), "@order");
    const menu = await screen.findByRole("listbox");
    await within(menu).findByText("order_totals");
    expect(within(menu).queryByText("orders")).not.toBeInTheDocument();
    await userEvent.keyboard("{Escape}");
    await userEvent.click(screen.getByRole("button", { name: "Remove orders" }));
    expect(useAssistantChat.getState().chips).toEqual([]);
  });

  it("sends the chips with the message", async () => {
    const a = actions();
    useAssistantChat.setState({ chips: [OBJECTS[2].chip] });
    render(<Composer actions={a} />);
    await userEvent.type(screen.getByRole("combobox"), "how many today{Enter}");
    expect(a.send).toHaveBeenCalledWith(
      expect.objectContaining({ chips: [OBJECTS[2].chip] }),
    );
  });
});
