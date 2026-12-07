import { describe, expect, it } from "vitest";
import { insertable, parseSlash, sameChip, SLASH_ACTIONS } from "../composer";

describe("the / actions (spec 0029 AC-24)", () => {
  it("offers DH Studio's own actions only", () => {
    expect(SLASH_ACTIONS.map((a) => a.name)).toEqual(["explain", "fix", "new"]);
  });

  it("reads an action and the rest of your text", () => {
    expect(parseSlash("/fix  use the orders table")).toEqual({
      action: "fix",
      name: "fix",
      rest: "use the orders table",
    });
    expect(parseSlash("  /Explain")).toMatchObject({ action: "explain" });
    expect(parseSlash("/new")).toMatchObject({ action: "new", rest: "" });
  });

  it("names an unknown action so it is not sent", () => {
    expect(parseSlash("/compact")).toEqual({
      action: null,
      name: "compact",
      rest: "",
    });
  });

  it("leaves plain text and a / later in the text alone", () => {
    expect(parseSlash("how many orders?")).toBeNull();
    expect(parseSlash("a/b test")).toBeNull();
  });
});

describe("@ chips (spec 0029 AC-25)", () => {
  const orders = {
    conn_id: "c1",
    kind: "table",
    schema: "public",
    name: "orders",
  } as const;

  it("the same object on the same connection is one chip", () => {
    expect(sameChip(orders, { ...orders })).toBe(true);
    expect(sameChip(orders, { ...orders, conn_id: "c2" })).toBe(false);
    expect(sameChip(orders, { ...orders, schema: "sales" })).toBe(false);
    expect(sameChip(orders, { ...orders, database: "shop" })).toBe(false);
  });
});

describe("Insert into editor (spec 0029 AC-19)", () => {
  it("is offered on SQL and Mongo code blocks only", () => {
    for (const lang of [
      "sql",
      "PostgreSQL",
      "mysql",
      "sqlite",
      "mongosh",
      "js",
    ]) {
      expect(insertable(lang), lang).toBe(true);
    }
    for (const lang of ["", "bash", "json", "python"]) {
      expect(insertable(lang), lang).toBe(false);
    }
  });
});
