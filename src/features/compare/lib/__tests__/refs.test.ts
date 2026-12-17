import { describe, expect, it } from "vitest";
import { engine_of, ref_engine, resolve_ref } from "../refs";

describe("engine_of", () => {
  it("compares MariaDB as MySQL, so a table compares across the two", () => {
    expect(engine_of("mariadb")).toBe("mysql");
    expect(engine_of("mysql")).toBe("mysql");
    expect(
      ref_engine({ conn_id: "c", conn_key: "mariadb:app@db", table: "t" }),
    ).toBe("mysql");
  });

  it("keeps the other engines as they are", () => {
    expect(engine_of("documentdb")).toBe("mongodb");
    expect(engine_of("postgres")).toBe("postgres");
    expect(engine_of("sqlite")).toBe("sqlite");
  });
});

describe("refs under spec 0032 keys", () => {
  const saved = {
    Orders: {
      id: "A",
      kind: "mysql" as const,
      host: "h",
      port: 3306,
      user: "u",
      password: "",
      database: "",
    },
  };

  it("tells a saved key's engine from its saved entry", () => {
    expect(
      ref_engine({ conn_id: "c", conn_key: "saved:A", table: "t" }, saved),
    ).toBe("mysql");
    expect(
      ref_engine({ conn_id: "c", conn_key: "saved:gone", table: "t" }, saved),
    ).toBeNull();
    expect(ref_engine({ conn_id: "c", conn_key: "", table: "t" })).toBeNull();
    expect(
      ref_engine({ conn_id: "c", conn_key: "mongodb+srv:u@h/d", table: "t" }),
    ).toBe("mongodb");
  });

  it("finds a reopened session by key, or by a key it claimed", () => {
    const open = [
      { id: "n1", name: "x", kind: "postgres" as const, conn_key: "saved:A" },
      {
        id: "n2",
        name: "y",
        kind: "postgres" as const,
        conn_key: "saved:B",
        claim_keys: ["postgres:orders"],
      },
    ];
    expect(
      resolve_ref({ conn_id: "old", conn_key: "saved:A", table: "t" }, open)
        ?.id,
    ).toBe("n1");
    expect(
      resolve_ref(
        { conn_id: "old", conn_key: "postgres:orders", table: "t" },
        open,
      )?.id,
    ).toBe("n2");
    expect(
      resolve_ref({ conn_id: "old", conn_key: "", table: "t" }, open),
    ).toBeNull();
  });
});
