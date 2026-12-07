import type { ReactNode } from "react";
import {
  Activity,
  Code,
  GitCompareArrows,
  Workflow,
  Network,
  History,
  House,
  Loader2,
  Monitor,
  Moon,
  Plug,
  SlidersHorizontal,
  SquarePlus,
  Sun,
  Table2,
  Terminal,
  Unplug,
  Blocks,
  Sparkles,
} from "lucide-react";
import {
  findOwnerLeaf,
  tabKey,
  tabLabel,
  useStudioStore,
  type PaletteKeywords,
} from "@/shared/store";
import type { ThemeMode } from "@/shared/theme/theme";
import { connectSaved, needsPassword } from "@/features/connections";
import { WEB } from "@/shared/api/web";
import { isTauri } from "@/shared/lib/runtime";
import { askAssistant } from "@/shared/components/query-editor/assistant-requests";
import { lastRunFailure } from "@/shared/components/query-editor/handles";
import type { ConnectionInfo } from "@/shared/api";
import type { SavedConnParams } from "@/shared/store";
import {
  canMonitor,
  getActiveSchema,
  isMysqlKind,
  listDatabases,
  listSchemaObjects,
  listSchemasIn,
  tableSchema,
  type TableInfo,
} from "@/shared/api";
import { DBIcons, IconTypeMap } from "@/shared/components/icons/types";
import { basename } from "@/shared/lib/utils";
import { openActiveRelationDiagram } from "./tools";
import {
  openAggregationPicked,
  openPipelineFile,
} from "@/features/aggregation-builder";
import { openQueryBuilderPicked } from "@/features/query-builder";

export interface PaletteItem {
  id: string;
  label: string;
  hint?: string;
  /** Shown next to the label (connection / scope). */
  scope?: string;
  /** Groups items under a header in quick-open/schema-open mode. Items
   *  without a section (commands mode) render as one flat list, matching
   *  the palette's original behavior. */
  section?: string;
  icon: ReactNode;
  /** A resolved string means "run failed" — shown at the bottom of the
   *  palette instead of closing it, so a fallback item (see
   *  `buildTableItems`'s exact-match suggestion) can report "Table not
   *  found"/"Schema not found" instead of silently opening nothing or a
   *  broken tab. Every other item just returns void/undefined (success). */
  run: () => void | Promise<void | string>;
  /** Disabled items still render but can't be run. */
  disabled?: boolean;
  /** Filter-hint items (e.g. `schema:`) don't run/close the palette on
   *  select — they fill the query with this text instead, so the user can
   *  keep typing the rest (name/search) within that mode. */
  fillQuery?: string;
}

export type PaletteMode =
  | "commands"
  | "schema-open"
  | "quick-open"
  | "tables-only"
  | "connections-only"
  | "tabs-only"
  | "disconnect-only";

/** Every one of these (`>` included) is plain query text, not a separate UI
 *  state — typing/deleting a prefix switches mode live, and `rest` (the text
 *  after it) is what filters that mode's item list. The other five are
 *  user-customizable (Settings → Command Palette); `>` never is. */
export function resolveMode(
  query: string,
  keywords: PaletteKeywords,
): { mode: PaletteMode; rest: string } {
  if (query.startsWith(">")) {
    return { mode: "commands", rest: query.slice(1).trimStart() };
  }
  // `?? ""` guards against a stale persisted keyword set missing a key that
  // was added after it was saved — see `merge` in store.ts for the actual
  // fix; this is defense in depth so a gap here can never crash `.sort()`.
  const checks: [string, PaletteMode][] = [
    [keywords.schema ?? "", "schema-open"],
    [keywords.table ?? "", "tables-only"],
    [keywords.conn ?? "", "connections-only"],
    [keywords.tab ?? "", "tabs-only"],
    [keywords.diss ?? "", "disconnect-only"],
  ];
  // Longest keyword first, so a short custom keyword can't shadow a longer
  // one it happens to start with (e.g. table: "t" vs conn: "tc").
  checks.sort((a, b) => b[0].length - a[0].length);
  const q_lower = query.toLowerCase();
  for (const [prefix, mode] of checks) {
    if (prefix && q_lower.startsWith(prefix.toLowerCase())) {
      return { mode, rest: query.slice(prefix.length).trimStart() };
    }
  }
  return { mode: "quick-open", rest: query };
}

/** Whether a mode's item list depends on the fetched table/collection list —
 *  drives whether the palette bothers fetching at all. Deliberately excludes
 *  "quick-open" (no prefix): with several connections/schemas open, a table
 *  list mixed into the unscoped default was either the wrong connection's
 *  tables or last-active-schema-only — a table now only appears once the
 *  user types its own prefix, which is unambiguous about which connection/
 *  schema it's listing. */
export function modeNeedsTables(mode: PaletteMode): boolean {
  return mode === "schema-open" || mode === "tables-only";
}

/** The trigger text a mode's chip shows once fully typed/selected — the
 *  inverse of `resolveMode`'s prefix matching. */
export function labelForMode(
  mode: PaletteMode,
  keywords: PaletteKeywords,
): string {
  switch (mode) {
    case "commands":
      return ">";
    case "schema-open":
      return keywords.schema ?? "";
    case "tables-only":
      return keywords.table ?? "";
    case "connections-only":
      return keywords.conn ?? "";
    case "tabs-only":
      return keywords.tab ?? "";
    case "disconnect-only":
      return keywords.diss ?? "";
    case "quick-open":
      return "";
  }
}

/** The active connection (falls back to the first open one), or null with
 *  nothing open — also used by the native menu bar's action handler
 *  (`app/studio/native-menu.ts`) to resolve what "current connection"
 *  means for its File/Connection items. */
export function activeConn() {
  const s = useStudioStore.getState();
  return s.open.length === 0
    ? null
    : (s.open.find((c) => c.id === s.activeId) ?? s.open[0]);
}

/** Best-effort initial database context for a fresh Mongo console/collection
 *  tab: reuse the connection's last-used db, else the first database on the
 *  server. Mirrors the same fallback the console entry point already used. */
export async function resolveMongoDatabase(connId: string): Promise<string> {
  const s = useStudioStore.getState();
  let database = s.recentParams[connId]?.database ?? "";
  if (!database) {
    try {
      const { listDatabases } = await import("@/shared/api");
      const dbs = await listDatabases(connId);
      database = dbs[0] ?? "";
    } catch {
      /* console/collection still opens — `use <db>` sets context */
    }
  }
  return database;
}

export async function openMongoDatabaseAndConsole(
  connId: string,
  seedText?: string,
  seedFilePath?: string,
) {
  const database = await resolveMongoDatabase(connId);
  useStudioStore
    .getState()
    .openMongoConsole(connId, database, seedText, seedFilePath);
}

/** `database`, when given, opens exactly that database (a sibling database
 *  found via `fetchAllTables` below) instead of falling back to the
 *  connection's own last-used/default one. */
async function openMongoCollection(
  connId: string,
  name: string,
  database?: string,
) {
  const db = database ?? (await resolveMongoDatabase(connId));
  useStudioStore.getState().openMongo(connId, db, name);
}

async function openMongoCollectionSchema(
  connId: string,
  name: string,
  database?: string,
) {
  await openMongoCollection(connId, name, database);
  const s = useStudioStore.getState();
  const tab = s.workspaces[connId]?.active;
  if (tab) s.setPaneMode(connId, tabKey(tab), "schema");
}

/** A table/collection found for the palette's `table:`/`schema:` modes —
 *  `database` is set only for a SIBLING database (not the connection's own
 *  current one), so `run()` knows to pass an explicit override instead of
 *  relying on ambient connection state. `schema` is likewise only set for a
 *  schema OTHER than the connection's own currently active one (Postgres
 *  only — Mongo has no schema level, never sets it). */
export interface PaletteTable extends TableInfo {
  database?: string;
  schema?: string;
}

/** Whether `t` matches search text `q` (already trimmed/lowercased) — name
 *  or kind, the same two fields the results list itself shows. */
export function tableMatches(t: TableInfo, q: string): boolean {
  return t.name.toLowerCase().includes(q) || t.kind.toLowerCase().includes(q);
}

/** Bounds one lookup to `ms` — a stuck/unreachable database (a dropped
 *  connection with no error, just silence) would otherwise hang the whole
 *  `Promise.allSettled` group around it forever, since `.catch()` only
 *  handles a rejection, never a promise that simply never settles. */
function withTimeout<T>(p: Promise<T>, ms: number, fallback: T): Promise<T> {
  return Promise.race([
    p,
    new Promise<T>((resolve) => setTimeout(() => resolve(fallback), ms)),
  ]);
}
const SIBLING_LOOKUP_TIMEOUT_MS = 8000;

/** Every table/collection reachable from this connection OTHER than the
 *  active database+schema: other schemas of the connection's own database,
 *  plus every schema of every sibling database (Postgres — MongoDB has no
 *  schema level, so it's just every other database). One flat list, fetched
 *  in parallel; every individual lookup is bounded by `withTimeout` so a
 *  slow/unreachable target can't hang the whole search. Best-effort: a
 *  database/schema that fails to list (permissions, network) is just
 *  skipped, never a hard error. */
export async function fetchSiblingTables(
  connId: string,
  isMongo: boolean,
): Promise<PaletteTable[]> {
  const own_db = useStudioStore.getState().recentParams[connId]?.database;
  let sibling_dbs: string[];
  try {
    sibling_dbs = (await listDatabases(connId)).filter((d) => d !== own_db);
  } catch {
    return [];
  }
  const entries: PaletteTable[] = [];

  if (isMongo) {
    const results = await Promise.allSettled(
      sibling_dbs.map((db) =>
        withTimeout(
          listSchemaObjects(connId, "", "table", db),
          SIBLING_LOOKUP_TIMEOUT_MS,
          [],
        ).then((objs) =>
          objs.map((o) => ({ name: o.name, kind: "table", database: db })),
        ),
      ),
    );
    for (const r of results)
      if (r.status === "fulfilled") entries.push(...r.value);
    return entries;
  }

  const [own_schema, own_db_schemas, sibling_schema_lists] = await Promise.all([
    getActiveSchema(connId).catch(() => null),
    listSchemasIn(connId).catch(() => [] as string[]),
    Promise.allSettled(
      sibling_dbs.map((database) =>
        withTimeout(
          listSchemasIn(connId, database),
          SIBLING_LOOKUP_TIMEOUT_MS,
          [],
        ).then((schemas) => schemas.map((schema) => ({ database, schema }))),
      ),
    ),
  ]);

  const targets: { database?: string; schema: string }[] = own_db_schemas
    .filter((schema) => schema !== own_schema)
    .map((schema) => ({ schema }));
  for (const r of sibling_schema_lists) {
    if (r.status === "fulfilled") targets.push(...r.value);
  }

  const results = await Promise.allSettled(
    targets.map(({ database, schema }) =>
      withTimeout(
        listSchemaObjects(connId, schema, "table", database),
        SIBLING_LOOKUP_TIMEOUT_MS,
        [],
      ).then((objs) =>
        objs.map((o) => ({ name: o.name, kind: "table", database, schema })),
      ),
    ),
  );
  for (const r of results)
    if (r.status === "fulfilled") entries.push(...r.value);
  return entries;
}

/** `>` mode — the app-level command list (unchanged behavior/commands),
 *  plus a "Theme" section listing all three modes explicitly. */
export function buildCommandItems(theme: {
  mode: ThemeMode;
  setMode: (mode: ThemeMode) => void;
}): PaletteItem[] {
  const s = useStudioStore.getState();
  const list: PaletteItem[] = [];

  const active_conn = activeConn();
  const is_mongo = active_conn?.kind === "mongodb";
  const conn_scope = active_conn?.name;

  list.push({
    id: "view.home",
    label: "Go to Home",
    hint: "Connection landing page",
    icon: <House className="size-4" />,
    run: () => s.setView("home"),
  });
  list.push({
    id: "conn.close",
    label: "Disconnect current connection",
    hint: "Close the active connection",
    icon: <Terminal className="size-4" />,
    disabled: !active_conn,
    run: () => {
      if (active_conn) s.setDisconnectPendingId(active_conn.id);
    },
  });

  if (active_conn) {
    // SQL editor stays available for Mongo too (SQL-on-Mongo translation) —
    // only "Create table" (no DDL-table concept in Mongo) and "New NoSQL
    // console" (meaningless for a SQL database) are kind-exclusive.
    list.push({
      id: "tab.new-sql",
      label: "New SQL editor",
      hint: "Open a blank query tab",
      scope: conn_scope,
      icon: <Code className="size-4" />,
      run: () => s.openSql(active_conn.id),
    });
    if (!is_mongo) {
      list.push({
        id: "tab.new-table",
        label: "New table",
        hint: "Design and create a table",
        scope: conn_scope,
        icon: <SquarePlus className="size-4" />,
        run: () => s.openNewTable(active_conn.id),
      });
      if (
        active_conn.kind === "postgres" ||
        active_conn.kind === "sqlite" ||
        isMysqlKind(active_conn.kind)
      )
        list.push({
          id: "tab.query-builder",
          label: "New query builder",
          hint: "Build a SELECT card by card, with the rows after each clause",
          scope: conn_scope,
          icon: <Blocks className="size-4" />,
          run: () => openQueryBuilderPicked(active_conn.id),
        });
    } else {
      list.push({
        id: "tab.mongo-console",
        label: "New NoSQL console",
        hint: "JSON find / aggregate / shell commands",
        scope: conn_scope,
        icon: <Terminal className="size-4" />,
        run: () => {
          void openMongoDatabaseAndConsole(active_conn.id);
        },
      });
    }
    // The app wide assistant on the active editor tab (spec 0029 AC-32).
    const editor_tab = s.workspaces[active_conn.id]?.active;
    if (
      isTauri() &&
      (editor_tab?.kind === "sql" || editor_tab?.kind === "mongo-console")
    ) {
      const key = tabKey(editor_tab);
      list.push({
        id: "ai.explain",
        label: "Explain with AI",
        hint: "Explain the query in this editor tab",
        scope: conn_scope,
        icon: <Sparkles className="size-4" />,
        run: () => void askAssistant("explain", key),
      });
      list.push({
        id: "ai.fix",
        label: "Fix with AI",
        hint: "Fix the last failed run in this editor tab",
        scope: conn_scope,
        icon: <Sparkles className="size-4" />,
        disabled: !lastRunFailure(key),
        run: () => void askAssistant("fix", key),
      });
    }
    list.push({
      id: "tab.compare",
      label: "Compare tables",
      hint: "Structure and data differences between two tables",
      scope: conn_scope,
      icon: <GitCompareArrows className="size-4" />,
      run: () => s.openCompare(active_conn.id),
    });
    list.push({
      id: "tab.relation-diagram",
      label: "Open relation diagram",
      hint: is_mongo
        ? "Collections and their inferred links, as a diagram"
        : "Tables and their foreign keys, as a diagram",
      scope: conn_scope,
      icon: <Network className="size-4" />,
      run: () => void openActiveRelationDiagram(active_conn.id),
    });
    if (canMonitor(active_conn.kind))
      list.push({
        id: "tab.server-monitor",
        label: "Open server monitor",
        hint: "Live sessions, running queries and locks on this server",
        scope: conn_scope,
        icon: <Activity className="size-4" />,
        run: () => s.openMonitor(active_conn.id),
      });
    if (is_mongo) {
      list.push({
        id: "tab.aggregation",
        label: "New aggregation",
        hint: "Build a pipeline card by card, with each stage previewed",
        scope: conn_scope,
        icon: <Workflow className="size-4" />,
        run: () => void openAggregationPicked(active_conn.id),
      });
      if (!WEB)
        list.push({
          id: "tab.aggregation-file",
          label: "Open pipeline file",
          hint: "A saved .js or .json pipeline, as cards",
          scope: conn_scope,
          icon: <Workflow className="size-4" />,
          run: () => void openPipelineFile(active_conn.id),
        });
    }
    list.push({
      id: "sidebar.tables",
      label: "Browse tables",
      hint: "Show the tables sidebar",
      scope: conn_scope,
      icon: <Table2 className="size-4" />,
      run: () => {
        s.openLeftPanel("tables");
        s.setView("workspace");
      },
    });
    list.push({
      id: "panel.activity",
      label: "Activity",
      hint: "Backend command log",
      scope: conn_scope,
      icon: <History className="size-4" />,
      run: () => {
        s.openLeftPanel("activity");
        s.setView("workspace");
      },
    });
  }

  const theme_options: { id: ThemeMode; label: string; icon: ReactNode }[] = [
    { id: "light", label: "Light", icon: <Sun className="size-4" /> },
    { id: "dark", label: "Dark", icon: <Moon className="size-4" /> },
    { id: "system", label: "System", icon: <Monitor className="size-4" /> },
  ];
  for (const opt of theme_options) {
    list.push({
      id: `theme.${opt.id}`,
      label: opt.label,
      section: "Theme",
      scope: theme.mode === opt.id ? "Current" : undefined,
      icon: opt.icon,
      run: () => theme.setMode(opt.id),
    });
  }

  return list;
}

/** `tab:` prefix mode (and a section of default quick-open) — jump to an
 *  already-open tab in the active connection's workspace. */
export function buildOpenTabItems(): PaletteItem[] {
  const s = useStudioStore.getState();
  const active_conn = activeConn();
  if (!active_conn) return [];
  const ws = s.workspaces[active_conn.id];
  return (ws?.tabs ?? []).map((tab) => {
    const key = tabKey(tab);
    return {
      id: `tab:${key}`,
      label: tabLabel(
        tab,
        s.sqlTabs[key]?.file_name ??
          (s.seedFilePaths[key] && basename(s.seedFilePaths[key])),
        s.sqlTabs[key]?.database,
      ),
      section: "Open tabs",
      icon: IconTypeMap[tab.kind],
      run: () => {
        const cur = useStudioStore.getState().workspaces[active_conn.id];
        const owner = cur && findOwnerLeaf(cur.layout, key);
        if (owner) s.selectTab(active_conn.id, owner.id, tab);
      },
    };
  });
}

/** Empty query → a short preview (just enough to show something's there,
 *  not the whole list); typed query → every match, not just whatever
 *  happened to land in the first `PREVIEW_COUNT`. Either way capped at
 *  `MATCH_CAP` — the results list renders every returned item (no
 *  pagination), so this is what keeps a huge schema from dumping thousands
 *  of DOM nodes at once. */
const PREVIEW_COUNT = 8;
const MATCH_CAP = 50;
function previewOrMatch(
  tables: PaletteTable[] | null,
  query: string,
): PaletteTable[] {
  const source = tables ?? [];
  const q = query.trim().toLowerCase();
  if (!q) return source.slice(0, PREVIEW_COUNT);
  return source.filter((t) => tableMatches(t, q)).slice(0, MATCH_CAP);
}

/** `database.table`/`schema.table`-aware scope label — blank when neither
 *  is set (a match in the connection's own currently active database AND
 *  schema needs no callout). */
function scopeOf(t: PaletteTable): string | undefined {
  const parts = [t.database, t.schema].filter((s): s is string => !!s);
  return parts.length > 0 ? parts.join(".") : undefined;
}

/** Resolves `name` (optionally typed as `schema.table`) to a real table/
 *  collection reachable from this connection — the command palette's "run
 *  it anyway" fallback for a name that isn't in the (capped) preview list.
 *  Tries the active database/schema first (cheap, the common case — the
 *  name just didn't happen to be in the loaded/capped list yet), then falls
 *  back to `fetchSiblingTables`'s broader search. Returns the resolved
 *  table, or a human-readable reason it couldn't be. */
export async function resolveExactTable(
  connId: string,
  isMongo: boolean,
  name: string,
): Promise<PaletteTable | string> {
  const dot = name.indexOf(".");
  const explicit_schema = dot > 0 ? name.slice(0, dot).trim() : undefined;
  const bare_name = (dot > 0 ? name.slice(dot + 1) : name).trim();
  const noun = isMongo ? "Collection" : "Table";
  if (!bare_name) return `${noun} not found: "${name}"`;

  try {
    if (isMongo) {
      const own_objs = await listSchemaObjects(connId, "", "table");
      if (own_objs.some((o) => o.name === bare_name)) {
        return { name: bare_name, kind: "table" };
      }
    } else {
      await tableSchema(connId, bare_name, undefined, explicit_schema);
      return { name: bare_name, kind: "table", schema: explicit_schema };
    }
  } catch {
    /* not in the active database/schema — broaden below */
  }

  const everywhere = await fetchSiblingTables(connId, isMongo);
  const hit = everywhere.find(
    (t) =>
      t.name === bare_name &&
      (!explicit_schema || t.schema === explicit_schema),
  );
  if (hit) return hit;

  return explicit_schema
    ? `Schema "${explicit_schema}" or table "${bare_name}" not found`
    : `${noun} "${bare_name}" not found`;
}

/** `table:` prefix mode — open a table/collection's Data view. */
export function buildTableItems(
  tables: PaletteTable[] | null,
  tables_loading: boolean,
  query: string,
  siblings_pending: boolean,
): PaletteItem[] {
  const s = useStudioStore.getState();
  const active_conn = activeConn();
  if (!active_conn) return [];
  const is_mongo = active_conn.kind === "mongodb";
  const noun = is_mongo ? "Collections" : "Tables";

  if (tables_loading) {
    return [
      {
        id: "tables:loading",
        label: `Loading ${noun.toLowerCase()}…`,
        section: noun,
        icon: <Table2 className="size-4" />,
        disabled: true,
        run: () => {},
      },
    ];
  }
  // Fire-and-forget: opening a table must be instant on Enter/click — the
  // tab appears right away and shows its OWN loading state while it fetches,
  // same as every other way of opening one. Only the "Open <query>" fallback
  // below (which has to resolve WHERE the table even is first) legitimately
  // awaits anything before the palette can close.
  const open_table = (t: PaletteTable) => {
    if (is_mongo) void openMongoCollection(active_conn.id, t.name, t.database);
    else s.openTable(active_conn.id, t.name, undefined, t.database, t.schema);
  };
  const matches = previewOrMatch(tables, query);
  const items: PaletteItem[] = matches.map((t) => ({
    id: `table:${t.database ?? ""}:${t.schema ?? ""}:${t.name}`,
    label: t.name,
    hint: t.kind,
    scope: scopeOf(t),
    section: noun,
    icon: <Table2 className="size-4" />,
    run: () => open_table(t),
  }));

  // Nothing already matched by that exact name (either no results at all,
  // or only partial matches) — offer to search every reachable schema/
  // database for it and open it if found, instead of leaving the user with
  // just a passive "not found" message and no way to actually try.
  const q = query.trim();
  const found_exact = matches.some((t) => t.name === q);
  if (q && !found_exact) {
    items.push({
      id: `table:run:${q}`,
      label: `Open "${q}"`,
      hint: "Search every schema/database and open if found",
      section: noun,
      icon: <Table2 className="size-4" />,
      run: async () => {
        const hit = await resolveExactTable(active_conn.id, is_mongo, q);
        if (typeof hit === "string") return hit;
        open_table(hit);
      },
    });
    // The cross-schema/database fetch is still in flight — surface that so
    // "not found yet" doesn't read as "not found", since a match may still
    // land once it resolves (the list re-renders on its own when it does).
    if (siblings_pending) {
      items.push({
        id: "table:searching",
        label: `Searching other schemas/databases for "${q}"…`,
        section: noun,
        icon: <Loader2 className="size-4 animate-spin" />,
        disabled: true,
        run: () => {},
      });
    }
  }
  return items;
}

/** `conn:` prefix mode (and a section of default quick-open) — switch to
 *  another currently-open connection. */
/** Whether an open connection is the same target as a saved entry. */
function isOpenAs(
  conn: ConnectionInfo,
  name: string,
  saved: SavedConnParams,
  recentParams: Record<string, SavedConnParams>,
): boolean {
  if (conn.kind !== (saved.kind || "postgres")) return false;
  if (!!conn.read_only !== !!saved.read_only) return false;
  if (conn.kind === "sqlite")
    return !!conn.source_path && conn.source_path === saved.source_path;
  const p = recentParams[conn.id];
  if (!p) return false;
  if (p.name === name) return true;
  return (
    p.host === saved.host &&
    p.port === saved.port &&
    p.user === saved.user &&
    p.database === saved.database
  );
}

/** `conn:` prefix mode: open connections switch, saved ones connect first. */
export function buildConnectionItems(): PaletteItem[] {
  const s = useStudioStore.getState();
  const active_conn = activeConn();
  const icon_of = (kind: string) => {
    const Icon = DBIcons[kind as keyof typeof DBIcons];
    return Icon ? <Icon className="size-4" /> : <Plug className="size-4" />;
  };
  const connected: PaletteItem[] = s.open.map((c) => ({
    id: `conn:${c.id}`,
    label: c.name,
    hint: c.id === active_conn?.id ? `${c.kind} · current` : c.kind,
    section: "Connected",
    icon: icon_of(c.kind),
    run: () => {
      s.setActive(c.id);
      s.setView("workspace");
    },
  }));
  const not_connected: PaletteItem[] = Object.entries(s.savedLocal)
    .filter(
      ([name, p]) => !s.open.some((c) => isOpenAs(c, name, p, s.recentParams)),
    )
    .map(([name, p]) => {
      const kind = p.kind || "postgres";
      return {
        id: `conn-saved:${name}`,
        label: name,
        hint: kind,
        section: "Not connected",
        icon: icon_of(kind),
        run: async () => {
          if (needsPassword(p, WEB))
            return "Enter this connection's password from the home screen.";
          try {
            await connectSaved(kind, { ...p, name });
          } catch (e) {
            return `Connection failed: ${String(e)}`;
          }
        },
      };
    });
  return [...connected, ...not_connected];
}

/** `diss:` prefix mode — disconnect any currently-open connection (not just
 *  the active one, unlike the `>` "Disconnect current connection" command). */
export function buildDisconnectItems(): PaletteItem[] {
  const s = useStudioStore.getState();
  return s.open.map((c) => {
    const Icon = DBIcons[c.kind];
    return {
      id: `diss:${c.id}`,
      label: c.name,
      hint: `Disconnect this ${c.kind} connection`,
      icon: Icon ? <Icon className="size-4" /> : <Unplug className="size-4" />,
      run: () => {
        useStudioStore.getState().setDisconnectPendingId(c.id);
      },
    };
  });
}

/** The palette's prefix keywords, surfaced as selectable suggestions so
 *  they're discoverable without already knowing the syntax — picking one
 *  fills the query with that prefix (via `fillQuery`) instead of running
 *  anything, so the user can keep typing the rest right after it. */
export function buildFilterHints(keywords: PaletteKeywords): PaletteItem[] {
  const hints: { prefix: string; fill: string; hint: string }[] = [
    { prefix: ">", fill: "> ", hint: "Run an app command" },
    {
      prefix: keywords.schema,
      fill: keywords.schema,
      hint: "Open a table/collection's schema view",
    },
    {
      prefix: keywords.table,
      fill: keywords.table,
      hint: "Search tables/collections only",
    },
    {
      prefix: keywords.conn,
      fill: keywords.conn,
      hint: "Search open connections only",
    },
    { prefix: keywords.tab, fill: keywords.tab, hint: "Search open tabs only" },
    {
      prefix: keywords.diss,
      fill: keywords.diss,
      hint: "Disconnect an open connection",
    },
  ];
  return hints
    .filter((h) => h.prefix.trim().length > 0)
    .map((h) => ({
      id: `hint:${h.prefix}`,
      label: h.prefix,
      hint: h.hint,
      section: "Filters",
      icon: <SlidersHorizontal className="size-4" />,
      fillQuery: h.fill,
      run: () => {},
    }));
}

/** `schema:` prefix mode — same table/collection list as quick-open, but
 *  every result opens in its Schema view instead of its Data view. */
export function buildSchemaOpenItems(
  tables: PaletteTable[] | null,
  tables_loading: boolean,
  query: string,
  siblings_pending: boolean,
): PaletteItem[] {
  const active_conn = activeConn();
  if (!active_conn) return [];
  const is_mongo = active_conn.kind === "mongodb";
  const noun = is_mongo ? "collections" : "tables";

  if (tables_loading) {
    return [
      {
        id: "schema:loading",
        label: `Loading ${noun}…`,
        icon: <Table2 className="size-4" />,
        disabled: true,
        run: () => {},
      },
    ];
  }

  const s = useStudioStore.getState();
  // Fire-and-forget — see the identical note on `buildTableItems`'s own
  // `open_table` for why this must stay synchronous.
  const open_structure = (t: PaletteTable) => {
    if (is_mongo)
      void openMongoCollectionSchema(active_conn.id, t.name, t.database);
    else s.openStructure(active_conn.id, t.name, t.database, t.schema);
  };
  const matches = previewOrMatch(tables, query);
  const items: PaletteItem[] = matches.map((t) => ({
    id: `schema:${t.database ?? ""}:${t.schema ?? ""}:${t.name}`,
    label: t.name,
    hint: `Open ${is_mongo ? "collection" : "table"} schema`,
    scope: scopeOf(t),
    icon: <Table2 className="size-4" />,
    run: () => open_structure(t),
  }));

  const q = query.trim();
  const found_exact = matches.some((t) => t.name === q);
  if (q && !found_exact) {
    items.push({
      id: `schema:run:${q}`,
      label: `Open "${q}"`,
      hint: "Search every schema/database and open if found",
      icon: <Table2 className="size-4" />,
      run: async () => {
        const hit = await resolveExactTable(active_conn.id, is_mongo, q);
        if (typeof hit === "string") return hit;
        open_structure(hit);
      },
    });
    if (siblings_pending) {
      items.push({
        id: "schema:searching",
        label: `Searching other schemas/databases for "${q}"…`,
        icon: <Loader2 className="size-4 animate-spin" />,
        disabled: true,
        run: () => {},
      });
    }
  }
  return items;
}
