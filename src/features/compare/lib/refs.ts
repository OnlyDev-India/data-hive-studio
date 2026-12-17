import type { ConnectionInfo, TableRef } from "@/shared/api";
import type { DdlDiffSection } from "@/shared/components/diff-grid";
import type { SavedConnParams } from "@/shared/store";

export type Engine = "sqlite" | "postgres" | "mysql" | "mongodb";

/** The engine a connection kind compares as. MariaDB is MySQL here, so a
 *  table can be compared across the two (spec 0025 AC-24). */
export function engine_of(kind: string): Engine {
  if (kind === "documentdb" || kind === "mongodb+srv") return "mongodb";
  if (kind === "mariadb") return "mysql";
  return kind as Engine;
}

/** The engine a side was picked on, known even while its connection is
 *  closed: a target key starts with the kind, a `saved:<id>` key is looked
 *  up among the saved entries. `null` when it can't be told (an empty key,
 *  or a saved entry since deleted). */
export function ref_engine(
  ref: TableRef,
  saved: Record<string, SavedConnParams> = {},
): Engine | null {
  if (!ref.conn_key) return null;
  if (ref.conn_key.startsWith("saved:")) {
    const id = ref.conn_key.slice("saved:".length);
    const entry = Object.values(saved).find((p) => p.id === id);
    return entry ? engine_of(entry.kind || "postgres") : null;
  }
  return engine_of(ref.conn_key.split(":")[0]);
}

/** The open connection behind a side: the same session, else a reopened
 *  session filed under the same key, or one that claimed the ref's older
 *  key (spec 0032 AC-8). */
export function resolve_ref(
  ref: TableRef | null,
  open: ConnectionInfo[],
): ConnectionInfo | null {
  if (!ref) return null;
  const key = ref.conn_key;
  return (
    open.find((c) => c.id === ref.conn_id) ??
    (key
      ? (open.find((c) => c.conn_key === key) ??
        open.find((c) => c.claim_keys?.includes(key)))
      : undefined) ??
    null
  );
}

export function ref_name(ref: TableRef): string {
  return [ref.database, ref.schema, ref.table].filter(Boolean).join(".");
}

export function diff_counts(sections: DdlDiffSection[]) {
  let add = 0,
    alter = 0,
    drop = 0;
  for (const s of sections)
    for (const r of s.rows) {
      const kind = "kind" in r ? r.kind : "update";
      if (kind === "insert") add++;
      else if (kind === "delete") drop++;
      else alter++;
    }
  return { add, alter, drop };
}
