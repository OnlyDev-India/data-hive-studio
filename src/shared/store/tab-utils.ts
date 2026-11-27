import type { ConnectionInfo } from "@/shared/api/types";
import type { GridFilter } from "@/shared/components/data-grid/types";

export type StudioTab =
  | {
      kind: "table";
      name: string;
      tabId: number;
      initialFilters?: GridFilter[];
      /** Postgres only. `undefined` = this connection's own primary
       *  database/active schema — every existing tab keeps this behavior
       *  with no migration. Set when a table is opened from a database/
       *  schema other than the connection's own (the sidebar catalog
       *  tree's multi-database browsing), so this tab keeps querying ITS
       *  target even while other tabs stay on (or switch to) a different
       *  one — see `open_object` in tables-view.tsx. */
      database?: string;
      schema?: string;
    }
  /** `conn_id` keeps the key unique across connections: `id` is a
   *  per-connection counter, and the store's per-tab maps (`sqlSeeds`,
   *  `sqlTabs`, ...) are global, so `sql:0` in two connections used to be
   *  the same entry. Absent only on tabs saved before this field existed
   *  (see `stampLegacySqlTabs`). */
  | {
      kind: "sql";
      id: number;
      conn_id?: string;
      /** Set on the assistant's agent tab for this connection (spec 0029
       *  AC-12), cleared on your first edit (AC-13). */
      agentOwner?: string;
    }
  | { kind: "new-table"; id: number }
  | {
      kind: "mongo";
      conn_id: string;
      database: string;
      collection: string;
      tabId: number;
      /** A filter document the grid starts with (compare's Open row). */
      initialFilter?: string;
    }
  /** MongoDB console (JSON query / aggregate / shell subset). Multiple per
   *  connection are allowed, like SQL editors. `database` is the console's
   *  initial db context (switchable via `use <db>` inside the editor). */
  | {
      kind: "mongo-console";
      conn_id: string;
      database: string;
      id: number;
      /** See the `sql` tab's `agentOwner`. */
      agentOwner?: string;
    }
  /** Singleton per connection — shows the currently selected activity entry. */
  | { kind: "activity" }
  /** Singleton per connection — the Users & Privileges tab (Postgres roles). */
  | { kind: "roles" }
  /** Singleton per connection — the live server monitor (spec 0025). */
  | { kind: "monitor" }
  /** Two tables side by side. Its setup lives in the store's `compareTabs`
   *  under this tab's key. */
  | { kind: "compare"; conn_id: string; id: number }
  /** An aggregation builder on one collection. Its pipeline lives in the
   *  store's `aggregationTabs` under this tab's key. */
  | {
      kind: "aggregation";
      conn_id: string;
      database: string;
      collection: string;
      id: number;
    }
  /** A SQL query builder (Postgres and SQLite). Its database, schema and
   *  clauses live in the store's `queryBuilderTabs` under this tab's key. */
  | { kind: "query-builder"; conn_id: string; id: number }
  /** A schema's relation diagram. One per database and schema, so opening it
   *  again focuses the tab. `database` undefined = the connection's own. */
  | {
      kind: "relation-diagram";
      conn_id: string;
      database?: string;
      schema?: string;
      id: number;
    };

/** `file_name`, when set, overrides the generic label for "sql"/"mongo-console"
 *  tabs once they've been saved to a file — see `SqlTabHandleBase.file_name`.
 *  A SQL tab without a file is named `sql@<database>` after the database
 *  selected in it (`SqlTabHandleBase.database`); until the editor has
 *  registered one it keeps the generic numbered label. A NoSQL console is
 *  named `console@<database>` the same way. */
export function tabLabel(
  tab: StudioTab,
  file_name?: string | null,
  database?: string | null,
): string {
  if (file_name) return file_name;
  if (tab.kind === "sql" && database) return `sql@${database}`;
  if (tab.kind === "mongo-console" && (database || tab.database))
    return `console@${database || tab.database}`;
  switch (tab.kind) {
    case "table":
      return tab.name;
    case "sql":
      return tab.id === 0 ? "SQL" : `SQL ${tab.id + 1}`;
    case "new-table":
      return "New table";
    case "mongo":
      return tab.collection;
    case "mongo-console":
      return tab.id === 0 ? "NoSQL console" : `NoSQL console ${tab.id + 1}`;
    case "activity":
      return "Activity";
    case "roles":
      return "Users & Privileges";
    case "monitor":
      return "Monitor";
    case "compare":
      return "Compare";
    case "aggregation":
      return "Aggregation";
    case "query-builder":
      return "Query builder";
    case "relation-diagram":
      return "Diagram";
  }
}

/** Hover title naming what a fixed label tab shows, when it has one. */
export function tabTitle(
  tab: StudioTab,
  conn: Pick<ConnectionInfo, "kind" | "name" | "source_path"> | undefined,
): string | undefined {
  if (tab.kind === "aggregation") return `${tab.database}.${tab.collection}`;
  if (tab.kind !== "relation-diagram" || !conn) return undefined;
  if (conn.kind === "sqlite")
    return conn.source_path?.split(/[\\/]/).pop() ?? conn.name;
  const database = tab.database ?? conn.name;
  if (conn.kind === "mongodb" || !tab.schema) return database;
  return `${database}.${tab.schema}`;
}

export function tabKey(tab: StudioTab): string {
  switch (tab.kind) {
    case "table":
      return `table:${tab.tabId}:${tab.database ?? ""}.${tab.schema ?? ""}.${tab.name}`;
    case "sql":
      return tab.conn_id ? `sql:${tab.conn_id}:${tab.id}` : `sql:${tab.id}`;
    case "new-table":
      return `new-table:${tab.id}`;
    case "mongo":
      return `mongo:${tab.conn_id}:${tab.database}.${tab.collection}:${tab.tabId}`;
    case "mongo-console":
      return `mongo-console:${tab.conn_id}:${tab.id}`;
    case "activity":
      return "activity";
    case "roles":
      return "roles";
    case "monitor":
      return "monitor";
    case "compare":
      return `compare:${tab.conn_id}:${tab.id}`;
    case "aggregation":
      return `aggregation:${tab.conn_id}:${tab.id}`;
    case "query-builder":
      return `query-builder:${tab.conn_id}:${tab.id}`;
    case "relation-diagram":
      return `relation-diagram:${tab.conn_id}:${tab.id}`;
  }
}

export function tabEquals(a: StudioTab, b: StudioTab | null): boolean {
  if (!b) return false;
  if (a.kind !== b.kind) return false;
  if (a.kind === "table") return b.kind === "table" && a.tabId === b.tabId;
  if (a.kind === "sql" || a.kind === "new-table") {
    return (b.kind === "sql" || b.kind === "new-table") && a.id === b.id;
  }
  if (a.kind === "mongo") {
    return (
      b.kind === "mongo" &&
      a.conn_id === b.conn_id &&
      a.database === b.database &&
      a.collection === b.collection &&
      a.tabId === b.tabId
    );
  }
  if (a.kind === "compare") {
    return b.kind === "compare" && a.conn_id === b.conn_id && a.id === b.id;
  }
  if (a.kind === "aggregation") {
    return b.kind === "aggregation" && a.conn_id === b.conn_id && a.id === b.id;
  }
  if (a.kind === "query-builder") {
    return (
      b.kind === "query-builder" && a.conn_id === b.conn_id && a.id === b.id
    );
  }
  if (a.kind === "relation-diagram") {
    return (
      b.kind === "relation-diagram" && a.conn_id === b.conn_id && a.id === b.id
    );
  }
  if (a.kind === "mongo-console") {
    return (
      b.kind === "mongo-console" && a.conn_id === b.conn_id && a.id === b.id
    );
  }
  return true;
}
