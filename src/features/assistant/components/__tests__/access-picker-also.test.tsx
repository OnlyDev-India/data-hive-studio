import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { AiAccessView } from "@/shared/api/ai";

const aiAccessSet = vi.fn();
vi.mock("@/shared/api/ai", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/shared/api/ai")>()),
  aiAccessSet: (...args: unknown[]) => aiAccessSet(...args),
}));

const { AccessPicker, alsoSavedNote } = await import("../access-picker");

const view = (over: Partial<AiAccessView> = {}): AiAccessView => ({
  level: "schema",
  explicit: true,
  saved: true,
  production: false,
  provider_label: "Anthropic",
  saved_name: "Orders",
  also: [{ name: "Orders prod", level: "schema" }],
  ...over,
});

beforeEach(() => aiAccessSet.mockReset().mockResolvedValue("off"));

// spec 0030 AC-9: two saved entries for one target.
describe("the access picker with more than one matching entry", () => {
  it("names each other match and its level", () => {
    expect(alsoSavedNote(view())).toBe(
      "Also saved as Orders prod (Schema only), the stricter level applies.",
    );
    expect(
      alsoSavedNote(
        view({
          also: [
            { name: "A", level: "off" },
            { name: "B", level: "schema_results" },
          ],
        }),
      ),
    ).toBe(
      "Also saved as A (Off) and B (Schema and results), the stricter level applies.",
    );
    expect(alsoSavedNote(view({ also: [] }))).toBeNull();
  });

  it("shows the note in the menu and sets the entry Rust reported", async () => {
    const onChanged = vi.fn();
    render(<AccessPicker access={view()} onChanged={onChanged} />);
    await userEvent.click(screen.getByRole("button"));
    expect(
      await screen.findByText(/Also saved as Orders prod \(Schema only\)/),
    ).toBeTruthy();
    await userEvent.click(screen.getByText("Off"));
    expect(aiAccessSet).toHaveBeenCalledWith("Orders", "off", false);
    expect(onChanged).toHaveBeenCalled();
  });
});
