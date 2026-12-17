import { beforeEach, describe, expect, it } from "vitest";
import {
  columnLayoutKey,
  loadColumnLayout,
  saveColumnLayout,
  sweepLegacyColumnLayouts,
  type ColumnLayout,
} from "../column-layout-storage";

const layout: ColumnLayout = {
  version: 1,
  column_order: ["b", "a"],
  col_widths: { a: 120 },
  pinned: [],
  hidden: [],
  sort_keys: [],
};

beforeEach(() => localStorage.clear());

describe("column layout keys (spec 0032 AC-5)", () => {
  it("files by conn_key, so a new session of the same connection finds it", () => {
    // Two sessions (different conn_id) share one conn_key.
    const first = columnLayoutKey("saved:A", "orders", "public", "users");
    saveColumnLayout(first, layout);
    const reconnect = columnLayoutKey("saved:A", "orders", "public", "users");
    expect(loadColumnLayout(reconnect)).toEqual(layout);
    expect(first).toBe("v2:saved:A::orders::public::users");
  });

  it("keeps the same table on another server apart", () => {
    saveColumnLayout(
      columnLayoutKey("postgres:u@a:5432/orders", "orders", "public", "t"),
      layout,
    );
    expect(
      loadColumnLayout(
        columnLayoutKey("postgres:u@b:5432/orders", "orders", "public", "t"),
      ),
    ).toBeNull();
  });

  it("saves nothing for a connection with no key", () => {
    expect(columnLayoutKey(null, "d", "s", "t")).toBeNull();
    saveColumnLayout(columnLayoutKey(null, "d", "s", "t"), layout);
    expect(localStorage.length).toBe(0);
  });
});

describe("legacy sweep (spec 0032 AC-8)", () => {
  it("removes layouts keyed by the old session id and keeps v2 ones", () => {
    localStorage.setItem(
      "dh-studio:grid-layout:6f1c2a5e-0000-4000-8000-000000000000::d::s::t",
      "{}",
    );
    localStorage.setItem("dh-studio:grid-layout:v2:saved:A::d::s::t", "{}");
    localStorage.setItem("pg.pinIds", "[]");
    sweepLegacyColumnLayouts();
    expect(Object.keys(localStorage).sort()).toEqual([
      "dh-studio:grid-layout:v2:saved:A::d::s::t",
      "pg.pinIds",
    ]);
  });
});
