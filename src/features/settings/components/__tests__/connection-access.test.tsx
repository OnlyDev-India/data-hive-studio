import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { AiAccessList, AiAccessRow } from "@/shared/api/ai";

const aiAccessSet = vi.fn();
const aiAccessList = vi.fn();
vi.mock("@/shared/api/ai", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/shared/api/ai")>()),
  aiAccessSet: (...args: unknown[]) => aiAccessSet(...args),
  aiAccessList: () => aiAccessList(),
}));

const { ConnectionAccess, filterAccessRows, levelText, siblingNote } =
  await import("../connection-access");

const row = (over: Partial<AiAccessRow> = {}): AiAccessRow => ({
  name: "Orders",
  kind: "postgres",
  label: null,
  level: "schema_results",
  explicit: false,
  production: false,
  siblings: [],
  ...over,
});

const list = (saved: AiAccessRow[], extra: Partial<AiAccessList> = {}) => ({
  saved,
  unsaved: [],
  provider_label: "Anthropic",
  ...extra,
});

beforeEach(() => {
  aiAccessSet.mockReset().mockResolvedValue("schema");
  aiAccessList.mockReset();
});

describe("Connection access rows (spec 0031)", () => {
  it("reads the label rule or the explicit level (AC-1)", () => {
    expect(levelText("schema", false)).toBe("Follows label (Schema only)");
    expect(levelText("schema_results", false)).toBe(
      "Follows label (Schema and results)",
    );
    expect(levelText("off", true)).toBe("Off");
  });

  it("names siblings on the same target, and none without (AC-4)", () => {
    expect(
      siblingNote(
        row({ siblings: [{ name: "Orders prod", level: "schema" }] }),
      ),
    ).toBe(
      "Same server as Orders prod (Schema only), the stricter level applies.",
    );
    expect(
      siblingNote(
        row({
          kind: "sqlite",
          siblings: [
            { name: "A", level: "off" },
            { name: "B", level: "schema_results" },
          ],
        }),
      ),
    ).toBe(
      "Same file as A (Off) and B (Schema and results), the stricter level applies.",
    );
    expect(siblingNote(row())).toBeNull();
  });

  it("filters by name, engine and label, ignoring case (AC-6)", () => {
    const rows = [
      row({ name: "Orders prod", label: "Production" }),
      row({ name: "billing", kind: "mysql", label: "Staging" }),
      row({ name: "cache", kind: "sqlite" }),
    ];
    expect(filterAccessRows(rows, "PROD").map((r) => r.name)).toEqual([
      "Orders prod",
    ]);
    expect(filterAccessRows(rows, "mysql").map((r) => r.name)).toEqual([
      "billing",
    ]);
    expect(filterAccessRows(rows, "SQLite").map((r) => r.name)).toEqual([
      "cache",
    ]);
    expect(filterAccessRows(rows, "staging").map((r) => r.name)).toEqual([
      "billing",
    ]);
    expect(filterAccessRows(rows, "zzz")).toEqual([]);
  });

  it("shows the filter box only past 8 rows (AC-6)", async () => {
    const many = (n: number) =>
      Array.from({ length: n }, (_, i) => row({ name: `conn ${i}` }));
    aiAccessList.mockResolvedValue(list(many(8)));
    const { unmount } = render(<ConnectionAccess />);
    await screen.findByText("conn 7");
    expect(screen.queryByLabelText("Filter connections")).toBeNull();
    unmount();

    aiAccessList.mockResolvedValue(list(many(9)));
    render(<ConnectionAccess />);
    const box = await screen.findByLabelText("Filter connections");
    await userEvent.type(box, "nonsense");
    expect(screen.getByText("No connections match")).toBeTruthy();
  });

  it("Follow label clears the level and reloads the list (AC-2)", async () => {
    aiAccessList.mockResolvedValue(
      list([row({ level: "off", explicit: true })]),
    );
    render(<ConnectionAccess />);
    await userEvent.click(
      await screen.findByRole("button", { name: "AI access for Orders" }),
    );
    await userEvent.click(await screen.findByText("Follow label"));
    expect(aiAccessSet).toHaveBeenCalledWith("Orders", null, false);
    await waitFor(() => expect(aiAccessList).toHaveBeenCalledTimes(2));
  });

  it("asks before raising Production, and Cancel leaves it (AC-3)", async () => {
    aiAccessSet.mockRejectedValueOnce("needs_production_ack");
    aiAccessList.mockResolvedValue(
      list([row({ label: "Production", production: true, level: "schema" })]),
    );
    render(<ConnectionAccess />);
    await userEvent.click(
      await screen.findByRole("button", { name: "AI access for Orders" }),
    );
    await userEvent.click(await screen.findByText("Schema and results"));
    expect(
      await screen.findByText("Send production rows to Anthropic?"),
    ).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(aiAccessSet).toHaveBeenCalledTimes(1);
  });

  it("shows open unsaved connections as read only rows (AC-5)", async () => {
    aiAccessList.mockResolvedValue(
      list([], {
        unsaved: [
          {
            conn_id: "c1",
            name: "scratch.db",
            kind: "sqlite",
            label: "Production",
            level: "schema",
          },
        ],
      }),
    );
    render(<ConnectionAccess />);
    expect(
      await screen.findByText("Not saved, follows its label (Schema only)"),
    ).toBeTruthy();
    expect(screen.queryByRole("button", { name: /AI access for/ })).toBeNull();
  });
});
