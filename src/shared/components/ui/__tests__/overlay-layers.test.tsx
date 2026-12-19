import { describe, expect, it, vi } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuTrigger,
  Dialog,
  DialogContent,
  DialogTitle,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
  Popover,
  PopoverContent,
  PopoverTrigger,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/shared/components/ui";
import {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from "@/shared/components/ui/tooltip";

/**
 * The stacking layer an element paints on: the `z-N` class of its outermost
 * ancestor that has one. Popups wrap their content in an `isolate` positioner,
 * so the positioner's layer, not the inner content's, decides whether the
 * popup draws above or below a dialog.
 */
function stack_layer(el: Element | null): number {
  let layer = 0;
  while (el) {
    const m = el.getAttribute("class")?.match(/(?:^|\s)z-(\d+)(?:\s|$)/);
    if (m) layer = Number(m[1]);
    el = el.parentElement;
  }
  return layer;
}

function dialog_layer(): number {
  return stack_layer(document.querySelector("[data-slot=dialog-content]"));
}

/** An open dialog, like the Settings window, holding the popup under test. */
function InDialog({ children }: { children: ReactNode }) {
  return (
    <Dialog open>
      <DialogContent>
        <DialogTitle>Settings</DialogTitle>
        {children}
      </DialogContent>
    </Dialog>
  );
}

// A floating popup opened from inside a Dialog (the Settings dialog's
// "Add API key" menu, for one) must sit above the dialog, or it renders
// behind it and looks like nothing happened.
describe("floating popups inside a Dialog", () => {
  it("draws a dropdown menu above the dialog once its trigger is clicked", async () => {
    const user = userEvent.setup();
    render(
      <InDialog>
        <DropdownMenu>
          <DropdownMenuTrigger>Add API key</DropdownMenuTrigger>
          <DropdownMenuContent>
            <DropdownMenuItem>OpenAI</DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      </InDialog>,
    );

    await user.click(screen.getByRole("button", { name: "Add API key" }));

    const item = await screen.findByRole("menuitem", { name: "OpenAI" });
    expect(stack_layer(item)).toBeGreaterThan(dialog_layer());
  });

  it("draws a popover above the dialog", async () => {
    render(
      <InDialog>
        <Popover defaultOpen>
          <PopoverTrigger>Pick</PopoverTrigger>
          <PopoverContent>Popover body</PopoverContent>
        </Popover>
      </InDialog>,
    );

    const body = await screen.findByText("Popover body");
    expect(stack_layer(body)).toBeGreaterThan(dialog_layer());
  });

  it("draws a tooltip above the dialog", async () => {
    render(
      <InDialog>
        <TooltipProvider>
          <Tooltip defaultOpen>
            <TooltipTrigger>Info</TooltipTrigger>
            <TooltipContent>Tooltip text</TooltipContent>
          </Tooltip>
        </TooltipProvider>
      </InDialog>,
    );

    const tip = await screen.findByText("Tooltip text");
    expect(stack_layer(tip)).toBeGreaterThan(dialog_layer());
  });

  it("draws a right click menu above the dialog", async () => {
    const user = userEvent.setup();
    render(
      <InDialog>
        <ContextMenu>
          <ContextMenuTrigger>Saved query</ContextMenuTrigger>
          <ContextMenuContent>
            <ContextMenuItem>Rename</ContextMenuItem>
          </ContextMenuContent>
        </ContextMenu>
      </InDialog>,
    );

    await user.pointer({
      keys: "[MouseRight]",
      target: screen.getByText("Saved query"),
    });

    const item = await screen.findByRole("menuitem", { name: "Rename" });
    expect(stack_layer(item)).toBeGreaterThan(dialog_layer());
  });

  it("draws a select list above the dialog", async () => {
    const user = userEvent.setup();
    render(
      <InDialog>
        <Select defaultValue="px">
          <SelectTrigger aria-label="Font size unit">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value="px">px</SelectItem>
            <SelectItem value="rem">rem</SelectItem>
          </SelectContent>
        </Select>
      </InDialog>,
    );

    await user.click(screen.getByRole("combobox", { name: "Font size unit" }));

    const option = await screen.findByRole("option", { name: "rem" });
    expect(stack_layer(option)).toBeGreaterThan(dialog_layer());
  });

  it("puts every popup on the same layer, so none can hide another", async () => {
    render(
      <InDialog>
        <Popover defaultOpen>
          <PopoverTrigger>Pick</PopoverTrigger>
          <PopoverContent>Popover body</PopoverContent>
        </Popover>
        <DropdownMenu defaultOpen>
          <DropdownMenuTrigger>Menu</DropdownMenuTrigger>
          <DropdownMenuContent>
            <DropdownMenuItem>Item</DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      </InDialog>,
    );

    const popover = await screen.findByText("Popover body");
    const item = await screen.findByText("Item");
    expect(stack_layer(popover)).toBe(stack_layer(item));
  });
});

// The user facing flow behind the bug: open the menu from inside Settings,
// pick an entry, and keep the Settings window open.
describe("a dropdown menu used inside a Dialog", () => {
  function renderAddKeyMenu(onPick = vi.fn()) {
    render(
      <InDialog>
        <DropdownMenu>
          <DropdownMenuTrigger>Add API key</DropdownMenuTrigger>
          <DropdownMenuContent>
            <DropdownMenuItem onClick={() => onPick("openai")}>
              OpenAI
            </DropdownMenuItem>
            <DropdownMenuItem onClick={() => onPick("anthropic")}>
              Anthropic
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      </InDialog>,
    );
    return onPick;
  }

  it("runs the picked entry and closes the menu", async () => {
    const user = userEvent.setup();
    const onPick = renderAddKeyMenu();

    await user.click(screen.getByRole("button", { name: "Add API key" }));
    await user.click(await screen.findByRole("menuitem", { name: "Anthropic" }));

    expect(onPick).toHaveBeenCalledExactlyOnceWith("anthropic");
    await waitFor(() =>
      expect(screen.queryByRole("menuitem", { name: "Anthropic" })).toBeNull(),
    );
  });

  it("reports its open state on the trigger with aria-expanded", async () => {
    const user = userEvent.setup();
    renderAddKeyMenu();
    const trigger = screen.getByRole("button", { name: "Add API key" });

    expect(trigger).toHaveAttribute("aria-expanded", "false");
    await user.click(trigger);

    await waitFor(() => expect(trigger).toHaveAttribute("aria-expanded", "true"));
  });

  it("opens from the keyboard and picks an entry with Enter", async () => {
    const user = userEvent.setup();
    const onPick = renderAddKeyMenu();

    screen.getByRole("button", { name: "Add API key" }).focus();
    await user.keyboard("{Enter}");
    const first = await screen.findByRole("menuitem", { name: "OpenAI" });
    await waitFor(() => expect(first).toHaveFocus());
    await user.keyboard("{Enter}");

    expect(onPick).toHaveBeenCalledExactlyOnceWith("openai");
  });

  it("closes only the menu on Escape and leaves the dialog open", async () => {
    const user = userEvent.setup();
    renderAddKeyMenu();

    await user.click(screen.getByRole("button", { name: "Add API key" }));
    await screen.findByRole("menuitem", { name: "OpenAI" });
    await user.keyboard("{Escape}");

    await waitFor(() =>
      expect(screen.queryByRole("menuitem", { name: "OpenAI" })).toBeNull(),
    );
    expect(document.querySelector("[data-slot=dialog-content]")).not.toBeNull();
  });
});
