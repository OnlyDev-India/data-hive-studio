import { beforeEach, describe, expect, it, vi } from "vitest";

const { connectSaved } = vi.hoisted(() => ({ connectSaved: vi.fn() }));
vi.mock("@/features/connections", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/features/connections")>()),
  connectSaved,
}));

import { useStudioStore } from "@/shared/store";
import { reopenByKey } from "../reopen-connection";

beforeEach(() => {
  connectSaved.mockReset().mockResolvedValue({
    id: "fresh",
    name: "orders",
    kind: "postgres",
    conn_key: "saved:A",
  });
  useStudioStore.setState({ activeId: null, open: [], recent: [] } as never);
});

describe("reopenByKey (spec 0032 AC-3)", () => {
  it("reopens a saved:<id> key's entry after it was renamed", async () => {
    useStudioStore.setState({
      savedLocal: {
        "Orders prod": {
          id: "A",
          kind: "postgres",
          host: "h",
          port: 5432,
          user: "u",
          password: "pw",
          database: "orders",
        },
      },
    });
    const conn = await reopenByKey("saved:A");
    expect(typeof conn).not.toBe("string");
    expect(connectSaved).toHaveBeenCalledWith(
      "postgres",
      expect.objectContaining({ id: "A", name: "Orders prod" }),
    );
  });

  it("says so when no saved entry has that id", async () => {
    useStudioStore.setState({ savedLocal: {} });
    expect(await reopenByKey("saved:gone")).toMatch(/isn't saved/);
    expect(connectSaved).not.toHaveBeenCalled();
  });
});
