import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { AiProviderConfig } from "@/shared/api";
import { AccessPicker } from "../access-picker";
import { ProviderPicker } from "../provider-picker";

// Their menu labels must sit inside a menu group, or Base UI throws when
// the menu opens.
describe("assistant header menus", () => {
  it("the provider menu opens and lists the providers", async () => {
    const providers: AiProviderConfig[] = [
      { id: "a", kind: "agent", agent: "claude", label: "Claude Code" },
      {
        id: "k",
        kind: "api",
        api: "anthropic",
        label: "Anthropic",
        model: "m",
      },
    ];
    render(
      <ProviderPicker
        providers={providers}
        active={providers[0]}
        disabled={false}
        onPick={vi.fn()}
      />,
    );
    await userEvent.click(screen.getByRole("button"));
    expect(await screen.findByText(/starts a fresh conversation/)).toBeTruthy();
    expect(screen.getByText("Anthropic")).toBeTruthy();
  });

  it("the access menu opens and lists the levels", async () => {
    render(
      <AccessPicker
        access={{
          level: "schema",
          explicit: false,
          saved: true,
          production: false,
          provider_label: "Anthropic",
          saved_name: "db",
          also: [],
        }}
        onChanged={vi.fn()}
      />,
    );
    await userEvent.click(screen.getByRole("button"));
    expect(await screen.findByText(/Sent from this connection/)).toBeTruthy();
    expect(screen.getByText("Schema and results")).toBeTruthy();
  });
});
