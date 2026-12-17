import type { MonitorSettings } from "./monitor-settings";
import type {
  ActivityEntry,
  ConnGuard,
  ConnectionInfo,
  ExportPayload,
  QueryOp,
  SavedDbKind,
  TableRef,
} from "../api/types";
import type { GridFilter } from "@/shared/components/data-grid/types";
import type { StudioTab } from "./tab-utils";
import type { PendingChange } from "../components/data-grid/grid-context";
import type { PaneNode } from "./pane-layout";
import type { ShortcutBinding } from "../hooks/shortcut-registry";
import type { DelimitedListSettings } from "@/shared/components/query-editor/delimited-list";
import type { CatalogChange, TableDialogTarget } from "./table-dialogs";
import type {
  ImportSummary,
  LibraryDraft,
  LibraryItem,
  LibraryResult,
} from "../library/types";

/** Which top-level screen fills the workspace area. */
export type StudioView = "home" | "workspace";

/** A connection's saved tabs/layout + live editor text, as persisted to
 *  (and restored from) workspace_state.json — see
 *  `shared/store/workspace-persistence.ts`. */
export interface SavedWorkspace {
  workspace: WorkspaceTabs;
  sqlSeeds: Record<string, string>;
  /** Compare tab setups, keyed by tab key. Absent on older snapshots. */
  compareSetups?: Record<string, CompareSetup>;
  /** Aggregation builder setups, keyed by tab key. Absent on older snapshots. */
  aggregationSetups?: Record<string, AggregationSetup>;
  /** Query builder setups, keyed by tab key. Absent on older snapshots. */
  queryBuilderSetups?: Record<string, QueryBuilderSetup>;
  /** The file each SQL/console tab is tied to, keyed by tab key. Absent on
   *  older snapshots. */
  seedFilePaths?: Record<string, string>;
  /** Dragged diagram box positions: `"<database>|<schema>"` → table key →
   *  position. Absent on older snapshots. */
  relationLayouts?: RelationLayouts;
  /** The server monitor's rate, slow limit and Show idle (spec 0025).
   *  Absent on older snapshots. */
  monitorSettings?: MonitorSettings;
  /** MySQL: the sidebar lists `mysql`, `sys`, `information_schema` and
   *  `performance_schema` too (spec 0025 AC-6). Absent = hidden. */
  showSystemDatabases?: boolean;
}

export interface XY {
  x: number;
  y: number;
}

/** One connection's saved diagram layouts, keyed `"<database>|<schema>"`. */
export type RelationLayouts = Record<string, Record<string, XY>>;

/** What a compare tab compares. Persisted with its workspace; results never
 *  are. */
export interface CompareSetup {
  left: TableRef | null;
  right: TableRef | null;
  /** null = the default key (the shared primary key). */
  key_columns: string[] | null;
  excluded_columns: string[];
  /** "" = no filter. */
  filter: string;
}

export const EMPTY_COMPARE_SETUP: CompareSetup = {
  left: null,
  right: null,
  key_columns: null,
  excluded_columns: [],
  filter: "",
};

/** One aggregation builder card. `body` is the stage value as relaxed
 *  extended JSON text, the source of truth for every view of the card. */
export interface AggregationStage {
  id: string;
  op: string;
  body: string;
  enabled: boolean;
  collapsed: boolean;
  view: "form" | "json";
  note: string | null;
  title: string | null;
  /** Side chains of a main chain `$facet`, `$lookup` or `$unionWith`. A
   *  side chain card never has its own. */
  branches?: AggregationBranch[];
}

/** One side chain: a `$facet` output, or the `pipeline` of a `$lookup` or
 *  `$unionWith`. */
export interface AggregationBranch {
  key: string;
  stages: AggregationStage[];
}

/** An aggregation builder tab's pipeline and settings. Persisted with its
 *  workspace; previews and run results never are. */
export interface AggregationSetup {
  stages: AggregationStage[];
  selected_stage_id: string | null;
  /** How many source documents a preview reads (100 to 100,000). */
  preview_cap: number;
  auto_preview: boolean;
  /** A preview query's time limit (1,000 to 120,000 ms). */
  preview_time_ms: number;
  allow_disk_use: boolean;
  file_path: string | null;
  /** The last saved file text, for the unsaved check. */
  saved_text: string | null;
}

export const DEFAULT_AGGREGATION_SETUP: AggregationSetup = {
  stages: [],
  selected_stage_id: null,
  preview_cap: 1000,
  auto_preview: true,
  preview_time_ms: 10_000,
  allow_disk_use: false,
  file_path: null,
  saved_text: null,
};

/** The SQL clauses a query builder card can hold. */
export type ClauseKind =
  | "from"
  | "join"
  | "where"
  | "group"
  | "having"
  | "select"
  | "order"
  | "limit"
  | "update"
  | "set"
  | "delete"
  | "using"
  | "insert"
  | "values"
  | "conflict"
  | "returning"
  | "statement"
  | "cte"
  | "compound";

/** A subquery: a SELECT card list hanging off a card. The card's body
 *  holds `__dh_sub_<marker>` where the whole parenthesized subquery goes;
 *  a CTE or set operation card holds exactly one chain and no marker. */
export interface SubChain {
  id: string;
  /** Unique among the chains of the query or chain holding the card. */
  marker: number;
  name: string | null;
  /** SELECT cards in written order. */
  clauses: Clause[];
  collapsed: boolean;
}

/** One query builder card. `body` is the clause's SQL fragment without its
 *  keyword (`orders o`, `LEFT JOIN customers c ON ...`, `total > 10`), the
 *  source of truth for every view of the card. */
export interface Clause {
  /** Unique across the whole tab. */
  id: string;
  kind: ClauseKind;
  body: string;
  /** GROUP BY only: the aggregate list, such as `COUNT(*) AS n`. */
  aggregates: string | null;
  view: "form" | "sql";
  /** Its subqueries; absent means none. */
  chains?: SubChain[];
}

/** A statement query holds one card with any statement the cards can't
 *  show, kept as written. An upsert is an INSERT with an ON CONFLICT card. */
export type BuilderQueryKind =
  "select" | "update" | "delete" | "insert" | "statement";

/** One query on a builder tab: its cards in written order. */
export interface BuilderQuery {
  id: string;
  kind: BuilderQueryKind;
  /** Null shows the auto label. */
  name: string | null;
  clauses: Clause[];
}

/** A query builder tab's queries and settings. Persisted with its
 *  workspace; previews and run results never are. */
export interface QueryBuilderSetup {
  /** Postgres only; null on SQLite. */
  database: string | null;
  /** The Postgres default schema bare table names resolve to; null on
   *  SQLite. */
  schema: string | null;
  /** In canvas order. */
  queries: BuilderQuery[];
  /** The last is the current query; never empty while `queries` is not. */
  picked_query_ids: string[];
  selected_clause_id: string | null;
  /** How many FROM rows a preview reads (100 to 100,000). */
  preview_cap: number;
  auto_preview: boolean;
  /** A preview query's time limit (1,000 to 120,000 ms). */
  preview_time_ms: number;
}

function newCard(kind: ClauseKind, body = ""): Clause {
  return {
    id: crypto.randomUUID(),
    kind,
    body,
    aggregates: null,
    view: "form",
  };
}

/** A SELECT query with an empty SELECT card and a FROM card holding
 *  `from`, or `clauses` when given. */
export function selectQuery(from = "", clauses?: Clause[]): BuilderQuery {
  return {
    id: crypto.randomUUID(),
    kind: "select",
    name: null,
    clauses: clauses ?? [newCard("select"), newCard("from", from)],
  };
}

/** A tab saved before it held many queries: one clause list, SELECT
 *  wherever it ran. */
interface LegacySetup {
  clauses?: Clause[];
  queries?: BuilderQuery[];
  picked_query_ids?: string[];
}

/** A saved setup in the current shape: an old one becomes one SELECT query
 *  with the same card ids, its SELECT card moved first (or an empty one
 *  added). */
export function upgradeQueryBuilderSetup(
  saved: QueryBuilderSetup,
): QueryBuilderSetup {
  const s = saved as QueryBuilderSetup & LegacySetup;
  if (!Array.isArray(s.clauses) && Array.isArray(s.queries)) {
    const picked = (s.picked_query_ids ?? []).filter((id) =>
      s.queries.some((q) => q.id === id),
    );
    if (picked.length === 0 && s.queries.length > 0)
      picked.push(s.queries[0].id);
    return { ...s, picked_query_ids: picked };
  }
  const { clauses = [], ...rest } = s as LegacySetup &
    Omit<QueryBuilderSetup, "queries">;
  const select = clauses.find((c) => c.kind === "select") ?? newCard("select");
  const rest_cards = clauses.filter((c) => c.kind !== "select");
  if (!rest_cards.some((c) => c.kind === "from"))
    rest_cards.unshift(newCard("from"));
  const query = selectQuery("", [select, ...rest_cards]);
  return { ...rest, queries: [query], picked_query_ids: [query.id] };
}

export const DEFAULT_QUERY_BUILDER_SETUP: QueryBuilderSetup = {
  database: null,
  schema: null,
  queries: [],
  picked_query_ids: [],
  selected_clause_id: null,
  preview_cap: 1000,
  auto_preview: true,
  preview_time_ms: 10_000,
};

/** A SQL tab's starting database and schema; undefined is the
 *  connection's own. */
export interface SqlTarget {
  database?: string;
  schema?: string;
}

/** What a table or collection tab shows. */
export type PaneMode = "data" | "schema" | "diagram";

/** A tool the activity bar's tools menu offers. */
export type ToolId =
  "compare" | "relation-diagram" | "aggregation" | "query-builder";

/** User-customizable trigger prefixes for the command palette's quick-open
 *  sub-modes (schema-open / tables-only / connections-only / tabs-only).
 *  `>` (app commands) is reserved and not part of this set. */
export interface PaletteKeywords {
  schema: string;
  table: string;
  conn: string;
  tab: string;
  diss: string;
}

export const DEFAULT_PALETTE_KEYWORDS: PaletteKeywords = {
  schema: "schema:",
  table: "table:",
  conn: "conn:",
  tab: "tab:",
  diss: "diss:",
};

/** Handle a grid exposes to the status bar so it can show tab info and drive
 * the active table's limit/pagination/actions from the bottom bar. */
export interface GridBridge {
  rows: number;
  total: number;
  /** True while the COUNT behind `total` is still running. It is not part of
   *  `loading`: the rows can be on screen well before the count lands, so the
   *  status bar shows an ellipsis for the total instead of a stale 0. */
  total_pending?: boolean;
  /** True while the page rows are in flight — the action bar spins/disables
   *  Refresh and the grid blocks edits. */
  loading: boolean;
  /** Gives up on the page fetch in flight: the grid stops waiting, shows its
   *  "stopped" empty state, and drops whatever the database sends back. Only
   *  the table grid provides it. It does not cancel the statement on the
   *  server, which finishes on its own. */
  stop?: () => void;
  total_pages: number;
  page: number;
  set_page: (p: number) => void;
  page_size: number;
  set_page_size: (n: number) => void;
  /** Count of currently-selected CELLS — labels/gates the bulk-edit
   *  dialog's "Selection" mode, and gates "Delete Row(s)" (deleting acts on
   *  every row touched by the selection, not just a fully-selected one). */
  selected_cell_count: number;
  editable: boolean;
  /** The connection is read only (spec 0007), which is why `editable` is
   *  false: the action bar says so on the write buttons it disables. */
  read_only?: boolean;
  /** The table/collection name this grid is showing. */
  table: string;
  /** Buffer `value` (or NULL) into every currently-selected cell — the
   *  bulk-edit dialog's "Selection" mode. */
  bulk_edit_selection: (value: string | null) => void;
  /** Every real column (including hidden ones), in current display order
   *  (pin-partitioned, drag-reordered) — the column-visibility popover's
   *  checklist. */
  all_columns: string[];
  hidden_columns: string[];
  toggle_column_visibility: (col: string) => void;
  /** Drag `dragged` to just before/after `target`'s current position —
   *  the column-visibility popover's own drag-reorder, same action the
   *  header cells' drag handle uses. */
  reorder_column: (dragged: string, target: string) => void;
  /** Select the whole of `col` and scroll its header into view — the
   *  column-visibility popover's click on a column's name. */
  reveal_column: (col: string) => void;
  elapsed_ms: number | null;
  delete_rows: () => void;
  /** True while not-yet-inserted "pending" rows are being drafted. */
  pending_exists: boolean;
  /** Number of pending rows currently drafted. */
  pending_count: number;
  /** Begin drafting a new row: pins a blank pending row to the top of the grid. */
  start_pending: () => void;
  /** Commit all drafted pending rows as real records. `keepIds` limits which
   *  staged changes are applied (see {@link PendingChange}). */
  apply_pending: (keepIds?: Set<string>) => void;
  /** Discard all drafted pending rows. */
  cancel_pending: () => void;
  /** Render every pending change (insert drafts, cell edits, row deletions)
   *  as runnable SQL statements, or null when nothing is staged. */
  get_pending_sql: () => string | null;
  /** The same changes as Mongo shell commands for the Mongo console. Only
   *  Mongo grids set it. */
  get_pending_nosql?: () => string | null;
  /** Structured list of every buffered change for the apply diff dialog. */
  get_pending_changes: () => PendingChange[];
  refresh: () => void;
  /** Snapshot of the loaded result for exports (null when nothing loaded).
   *  Reflects the last fetched page as stored in the database — buffered,
   *  not-yet-applied edits are excluded. */
  get_export: () => ExportPayload | null;
  /** Structured SELECT matching the grid's current filters and sort, WITHOUT
   *  pagination — run it to fetch every matching row (used by exports). */
  get_filtered_op: () => Extract<QueryOp, { kind: "select" }>;
  /** `undefined` = this connection's own primary database/active schema —
   *  mirrors the Grid component's own `database`/`schema_name` props (see
   *  `grid.tsx`), so a consumer driven purely by the bridge (the export
   *  menu, not a direct child of Grid) can still target the right
   *  database/schema instead of silently defaulting to the connection's
   *  own primary one for a table opened from a sibling database. */
  database?: string;
  schema_name?: string;
}

/** A single data-grid row captured for the right-side JSON viewer. */
export interface JsonRow {
  conn_id: string;
  table: string;
  /** A real (already-inserted) row's 1-based DB row position — OR, when
   *  `is_pending` is true, the row's 0-based index within the pending/draft
   *  batch instead (not a real row position, since it hasn't been inserted
   *  yet). The two numberings overlap, so anything keying off row identity
   *  (e.g. the JSON viewer's row-switch detection) must fold `is_pending`
   *  into that key too, not use `row_number` alone. */
  row_number: number;
  /** True for a not-yet-inserted row from the grid's "add row" flow —
   *  `on_edit` buffers into that draft instead of the dirty-cells map. */
  is_pending?: boolean;
  data: Record<string, unknown>;
  /** "mongo" rows render/parse as BSON source (ObjectId, ISODate, …); anything
   *  else renders/parses as plain JSON (Postgres stores plain values). */
  kind?: "mongo" | "sql";
  /** Schema `data_type` per column, so the mongo editor can render ObjectId /
   *  ISODate constructors for columns that are really those BSON types. */
  col_types?: Record<string, string>;
  /** Write one changed top-level field back into the owning grid's buffered
   *  edits (so the toolbar Apply persists it). Absent ⇒ row is read-only. */
  on_edit?: (col: string, value: string | null) => void;
}

/** Life of a found update: `available` (known, not downloaded), `downloading`,
 *  `ready` (downloaded, waiting for Restart or app quit), `installing`. */
export type UpdatePhase = "available" | "downloading" | "ready" | "installing";

/** Per-connection tab/workspace state. */
export interface WorkspaceTabs {
  tabs: StudioTab[];
  /** The active tab of the FOCUSED pane (see `focusedPaneId`) — kept in
   *  sync by every pane-aware mutator. With no splits (the common case)
   *  this behaves exactly like a single global "active tab". */
  active: StudioTab | null;
  nextSqlId: number;
  nextNewTableId: number;
  nextTableId: number;
  nextMongoTabId: number;
  /** Absent on workspaces saved before compare tabs existed. */
  nextCompareId?: number;
  /** Absent on workspaces saved before aggregation tabs existed. */
  nextAggregationId?: number;
  /** Absent on workspaces saved before query builder tabs existed. */
  nextQueryBuilderId?: number;
  /** Absent on workspaces saved before relation diagram tabs existed. */
  nextRelationDiagramId?: number;
  /** Data/schema mode per table-tab instance, keyed by the tab's unique key. */
  paneModes: Record<string, PaneMode>;
  /** Split-view pane tree. A never-split workspace is a single leaf holding
   *  every open tab — see `pane-layout.ts` for the shape/invariants. */
  layout: PaneNode;
  /** Id of the leaf pane last interacted with (clicked into, selected a tab
   *  in, etc). New tabs open into this pane; the action bar reads `active`
   *  (this pane's active tab) to decide what it drives. */
  focusedPaneId: string;
}

/** Live handle from an open Schema tab with unsaved DDL drafts; the status
 *  bar renders Apply/Discard from it (mirrors GridBridge for data edits). */
export interface SchemaEditHandle {
  /** Number of DDL statements the next Apply would run. */
  count: number;
  /** True while an Apply is in flight — the status bar disables the buttons
   *  and shows a spinner on Apply. */
  busy: boolean;
  /** Runs the batch directly (no review dialog); resolves when the
   *  transaction finished (success or rolled-back failure), so close-guards
   *  can await it. */
  apply: () => void | Promise<void>;
  /** Opens the review dialog (a diff of every staged change); the actual
   *  run only happens once the user confirms there. Used by the action
   *  bar's primary button — `apply` stays the direct/no-dialog path for
   *  close-guards and the dropdown's "Apply" option. */
  review: () => void;
  discard: () => void;
}

/** Registered while a table pane's Schema editor is open; lets the status bar
 *  trigger the pane-level Refresh and the destructive Drop-table flow. */
export interface SchemaPaneHandle {
  /** True while an Apply is in flight — pane-level tools are disabled so a
   *  refresh/drop cannot race the running batch. */
  busy: boolean;
  /** Reload the schema from the database (discards nothing — drafts are
   *  reset only when the reloaded schema differs). */
  refresh: () => void;
  /** Ask the pane to open its confirm dialog for dropping the table. */
  drop: () => void;
}

/** Registered by every SQL editor tab while mounted. `save` writes the
 *  queries to a file the user picks, resolving false when cancelled;
 *  `run_all`/`run_target` drive the status bar's run controls. Generic —
 *  every SQL-shaped connection registers this much, independent of which
 *  database kind it targets. */
export interface SqlTabHandleBase {
  /** True whenever the editor has any non-empty text — drives Run All's
   *  enabled state. NOT the same as "unsaved" — see `is_dirty`. */
  has_text: boolean;
  /** True when the editor's text differs from what was last saved (or has
   *  never been saved and has text) — drives the tab-strip dirty dot, the
   *  close-confirmation prompt, and its button wording. Stays false right
   *  after a successful save even though `has_text` may still be true. */
  is_dirty: boolean;
  save: () => Promise<boolean>;
  run_all?: () => void;
  can_run_target?: boolean;
  run_target?: () => void;
  /** Whether the editor currently has a non-empty selection — lets the
   *  action bar's run-target button say "Run selection" only when that's
   *  actually true, and "Run query" (meaning: at the cursor) otherwise. */
  has_selection?: boolean;
  /** Summary of the currently active result tab, for the action bar's
   *  rows/time display — SQL query results have no GridBridge (they're not
   *  paginated/editable), so this is how that info reaches the action bar
   *  instead. Null when no result tab is active, it's still running, or it
   *  errored (nothing meaningful to show). */
  result?: { rows: number; is_select: boolean; elapsed_ms: number } | null;
  /** Basename of the file this editor was last saved to, or null if it's
   *  never been saved — the tab strip shows this instead of the generic
   *  "SQL"/"NoSQL console" label once set. */
  file_name?: string | null;
  /** Database currently selected in this SQL editor — names the tab
   *  `sql@<database>` in the tab strip (see `tabLabel`). */
  database?: string;
}

export type SqlTabHandle = SqlTabHandleBase;

/** One entry in the action-bar notification popover. */
export interface StudioNotification {
  id: string;
  kind: "success" | "error" | "info";
  title: string;
  /** Optional longer body (SQL, error text…), truncated in the list with the
   *  full text available via tooltip. */
  detail?: string;
  /** Epoch ms — used to sort and to display a time. */
  at: number;
  /** Whether this notification has been seen by the user. */
  read: boolean;
  /** Optional action button label (e.g. "Retry", "View details"). */
  actionLabel?: string;
  /** Callback invoked when the action button is clicked. Not serialized. */
  actionFn?: () => void;
  /** Longer description shown in a detail dialog when the user clicks "View". */
  description?: string;
}

// Connection parameters for one saved connection (PostgreSQL or MongoDB)
// persisted in localStorage so double-click reconnect works across restarts.
export interface SavedConnParams extends ConnGuard {
  /** The saved entry's permanent id (spec 0032 AC-1), from
   *  `list_local_connections`. Renames keep it. Absent on recent params and
   *  in the web build, which has no saved ids. */
  id?: string;
  /** Optional display name (saved/pinned connections). */
  name?: string;
  /** Which database kind this connection reopens. "documentdb" is stored
   *  distinctly from "mongodb" purely so the picker remembers which entry
   *  was chosen — it's connected to identically to "mongodb" either way
   *  (see `retry_writes`/`replica_set` for what actually differs). */
  kind: SavedDbKind;
  host: string;
  port: number;
  user: string;
  password: string;
  database: string;
  /** PostgreSQL only: SSL mode. */
  ssl_mode?: string;
  /** MongoDB only: auth source database (default "admin"). */
  auth_db?: string;
  /** MongoDB only: use mongodb+srv:// (DNS seedlist) instead of mongodb://. */
  srv?: boolean;
  /** MongoDB only: require TLS on a plain mongodb:// connection. */
  tls?: boolean;
  /** Path to a CA certificate file verifying the server's certificate. */
  ssl_ca_file?: string;
  /** Path to a client certificate for mutual TLS (mTLS). PostgreSQL: paired
   *  with `ssl_client_key_file`. MongoDB: a single PEM with both the
   *  certificate and its (unencrypted) private key. */
  ssl_client_cert_file?: string;
  /** PostgreSQL only: path to the client certificate's private key file. */
  ssl_client_key_file?: string;
  /** MongoDB only: disable retryable writes — required for Amazon DocumentDB. */
  retry_writes?: boolean;
  /** MongoDB only: replica set name — required by a real Amazon DocumentDB
   *  cluster (typically "rs0"). */
  replica_set?: string;
  /** Max pool connections (PostgreSQL default 12, MongoDB default 10). */
  pool_max?: number;
  /** Min pool connections kept open (PostgreSQL default 1, MongoDB default 0). */
  pool_min?: number;
  /** PostgreSQL: pool acquire timeout (default 30s). MongoDB: TCP connect
   *  timeout (default 10s). */
  connect_timeout_secs?: number;
  /** PostgreSQL default 15 minutes; MongoDB default never. */
  idle_timeout_secs?: number;
  /** PostgreSQL only: max lifetime of a pooled connection (default 30 minutes). */
  max_lifetime_secs?: number;
  /** MongoDB only: how long to keep trying to find a usable server (default 30s). */
  server_selection_timeout_secs?: number;
  /** Reach the database through an SSH tunnel — a set `ssh_host` is what
   *  means "enabled" here, mirroring `SshConfig` on the Rust side. */
  ssh_host?: string;
  ssh_port?: number;
  ssh_user?: string;
  /** "password" | "key". */
  ssh_auth_mode?: string;
  ssh_key_file?: string;
  /** Trust-on-first-use host key pin — see `ssh_tunnel::SshConfig`. */
  ssh_host_key_fingerprint?: string;
  ssh_password?: string;
  ssh_key_passphrase?: string;
  /** Web build only: keep the database and SSH passwords in this browser's
   *  storage, as plain text. False means they are asked for at connect time. */
  remember_secret?: boolean;
  /** Desktop only, in memory: no saved password was found, so
   *  connecting asks for one. */
  secret_missing?: boolean;
  /** SQLite only: real file path prefilled into the connect form. */
  source_path?: string | null;
}

/** What the landing form is editing (when prefill carries an edit target). */
export interface LandingEditTarget {
  oldName: string;
  name: string;
}

/** Where an import lands. `database`/`schema` omitted = the connection's own. */
export interface ImportTarget {
  connId: string;
  /** Omitted when opened from the activity bar: only a new table is offered. */
  table?: string;
  database?: string;
  schema?: string;
  /** Called after a committed import so the open grid can reload. */
  onImported?: () => void;
}

export interface StudioStore {
  // Connections
  open: ConnectionInfo[];
  activeId: string | null;
  recent: ConnectionInfo[];
  openConn: (conn: ConnectionInfo) => void;
  setActive: (id: string) => void;
  closeConn: (id: string) => void;
  updateConn: (id: string, patch: Partial<ConnectionInfo>) => void;

  /** Loaded once at startup from the last-saved workspace snapshot — a
   *  connection's saved tabs/layout/editor-text, waiting to be re-applied
   *  the instant the user reconnects to that same target (matched via
   *  `stableConnKey` in workspace-persistence.ts). `openConn` claims (and
   *  removes) the matching entry; nothing here ever auto-reconnects. */
  pendingWorkspaceRestore: Record<string, SavedWorkspace>;
  setPendingWorkspaceRestore: (map: Record<string, SavedWorkspace>) => void;
  /** Table/collection tabs brought back by a reconnect that wait for a
   *  reload before fetching rows, keyed by tab key. */
  pausedTabs: Record<string, true>;
  resumeTab: (key: string) => void;

  // View
  view: StudioView;
  setView: (view: StudioView) => void;

  // Sidebar chrome — ONE panel slot, one open flag, one "what's inside"
  // mode. The activity bar's icons just pick the mode (see
  // `selectLeftPanel`); open/closed behaves the same regardless of which
  // mode is showing.
  sidebarWidth: number;
  setSidebarWidth: (px: number) => void;
  /** The app wide assistant panel on the right (spec 0029 AC-1): open
   *  state and width (300 to 720 px), both kept across restarts. */
  assistantOpen: boolean;
  assistantWidth: number;
  setAssistantOpen: (open: boolean) => void;
  toggleAssistant: () => void;
  setAssistantWidth: (px: number) => void;
  leftPanelOpen: boolean;
  /** Which content the left panel slot shows. Doubles as its own memory of
   *  "what was showing" — unlike `leftPanelOpen`, it's never reset on
   *  close, so `toggleLeftPanelOpen` always comes back to the same mode. */
  leftPanelMode: "tables" | "activity";
  setLeftPanelOpen: (open: boolean) => void;
  /** Force the panel open on `mode` — for call sites that mean "show me
   *  this" unconditionally (command palette entries, navigating into a
   *  fresh view), not "toggle this". */
  openLeftPanel: (mode: "tables" | "activity") => void;
  /** Activity-bar icon click: switch to `mode` (opening if closed), or
   *  close if that exact mode is already showing. */
  selectLeftPanel: (mode: "tables" | "activity") => void;
  /** Generic open/closed toggle that doesn't touch which mode is selected —
   *  the connection-tabs collapse/expand button, the native menu's "Toggle
   *  Sidebar". */
  toggleLeftPanelOpen: () => void;
  /** Tools pinned onto the activity bar, in pin order. App wide, persisted. */
  pinnedTools: ToolId[];
  setToolPinned: (id: ToolId, pinned: boolean) => void;

  // Per-tab open/closed state for the "bottom split" every tab kind has
  // below its main content — grid results for a SQL/Mongo-console editor
  // tab (`editor-tab.tsx`), the JSON detail panel for a table/collection tab
  // (`table-pane.tsx`/`mongo-collection-pane.tsx`). Keyed the same
  // connection-scoped way `jsonRows` is (`` `${conn_id}\u0000${tabKey(tab)}` ``),
  // so two same-shaped tabs in different connections never collide; an
  // absent entry reads as closed, which is also a freshly opened tab's
  // starting state, so nothing has to initialize it. `setBottomPanelOpen`/
  // `toggleBottomPanel` are convenience wrappers for global chrome (title
  // bar button, native "Toggle Bottom Panel" menu command) that resolve the
  // currently ACTIVE tab's key fresh on every call; a caller that already
  // knows its own scope (the grid, the JSON viewer, `useBottomPanelSize`)
  // goes through `setBottomPanelOpenFor` directly.
  bottomPanelOpen: Record<string, boolean>;
  setBottomPanelOpen: (open: boolean) => void;
  toggleBottomPanel: () => void;
  setBottomPanelOpenFor: (scope: string, open: boolean) => void;
  jsonRows: Record<string, JsonRow | null>;
  setJsonRow: (scope: string, row: JsonRow | null) => void;

  // Grid bridges (active table grid -> status bar controls)
  gridBridges: Record<string, GridBridge | null>;
  setGridBridge: (key: string, bridge: GridBridge | null) => void;
  clearGridBridge: (key: string) => void;

  // Schema edit handles (active schema tab -> status bar Apply/Discard)
  schemaEdits: Record<string, SchemaEditHandle | null>;
  setSchemaEdit: (key: string, handle: SchemaEditHandle) => void;
  clearSchemaEdit: (key: string) => void;

  // Schema pane handles (open schema editor -> status bar Refresh/Drop table)
  schemaPanes: Record<string, SchemaPaneHandle | null>;
  setSchemaPane: (key: string, handle: SchemaPaneHandle) => void;
  clearSchemaPane: (key: string) => void;

  /** Registered by each New-table tab under its tab key; the action bar
   *  shows the Create button of whichever new-table tab is ACTIVE, enabled
   *  only while its generated SQL is valid. */
  newTables: Record<
    string,
    {
      create: () => void;
      creating: boolean;
      valid: boolean;
      has_draft: boolean;
    }
  >;
  setNewTable: (
    key: string,
    handle: {
      create: () => void;
      creating: boolean;
      valid: boolean;
      has_draft: boolean;
    },
  ) => void;
  clearNewTable: (key: string) => void;

  /** Registered by every SQL editor tab while mounted. */
  sqlTabs: Record<string, SqlTabHandle>;
  setSqlTab: (key: string, handle: SqlTabHandle) => void;
  clearSqlTab: (key: string) => void;

  /** Initial text handed to a freshly opened SQL/Mongo-console tab, keyed by
   *  its tab key. openSql/openMongoConsole(..., text) stashes it here; the
   *  tab reads it once on mount and closeTab deletes the entry. Also kept
   *  live thereafter via `updateSqlSeed` (called on every edit), so this
   *  doubles as "current unsaved text per tab" for workspace-persistence.ts. */
  sqlSeeds: Record<string, string>;
  updateSqlSeed: (key: string, text: string) => void;
  /** Set alongside sqlSeeds ONLY when the seed came from an actual file on
   *  disk (openFileTab), never from generated content (e.g. action-bar's
   *  "open pending edits as SQL"). When present, the tab treats the seed as
   *  already-saved (clean baseline, saves write back to this path) instead of unsaved new
   *  work — same lifecycle as sqlSeeds (deleted by closeTab). Kept live via
   *  `setSeedFilePath` whenever a tab saves to or opens a file, so the tab
   *  stays tied to its file across a disconnect and reconnect. */
  seedFilePaths: Record<string, string>;
  setSeedFilePath: (key: string, path: string) => void;
  /** The database and schema a SQL tab opened with (the query builder's
   *  Open in SQL editor), by tab key. Set once, deleted by closeTab. */
  sqlTargets: Record<string, SqlTarget>;
  /** Tabs that run their seed once on open (the assistant's Open in tab,
   *  spec 0026), by tab key. The tab takes it as it runs; closeTab drops
   *  what is left. */
  runOnOpen: Record<string, true>;
  /** True once for a tab opened to run on open, false after. */
  takeRunOnOpen: (key: string) => boolean;
  /** The database and schema a New table or New collection tab starts on,
   *  by tab key. Set once, deleted by closeTab. */
  newTableTargets: Record<string, SqlTarget>;

  /** Generic notification center (action-bar bell). Any feature can push a
   *  notification — e.g. applied schema changes, export results, failed
   *  operations. Newest first, capped, session-only. */
  notifications: StudioNotification[];
  pushNotification: (n: {
    kind: StudioNotification["kind"];
    title: string;
    detail?: string;
    actionLabel?: string;
    actionFn?: () => void;
    description?: string;
  }) => void;
  dismissNotification: (id: string) => void;
  clearNotifications: () => void;
  markRead: (id: string) => void;
  markAllRead: () => void;
  unreadCount: () => number;

  /** Floating toast queue — items appear near the bell icon, auto-dismiss
   *  after a short delay, and are removed from the queue. Separate from the
   *  persisted notification list (bell popover). */
  toastQueue: StudioNotification[];
  dismissToast: (id: string) => void;

  /** Live feed of backend commands (Activity sidebar). Fed by the
   *  `activity://entry` Tauri event; newest first, capped, session-only.
   *  Whether the feed is actually showing is `leftPanelOpen &&
   *  leftPanelMode === "activity"` (see the sidebar-chrome fields above) —
   *  it's not a separate flag here. */
  /** "Save app queries": whether "app" origin entries are stored and shown.
   *  Off by default. Persisted, and pushed to Rust on every change. */
  saveAppActivity: boolean;
  setSaveAppActivity: (enabled: boolean) => void;
  activity: ActivityEntry[];
  pushActivity: (entry: ActivityEntry) => void;
  /** Replace the whole list (hydration from get_activity on startup). */
  setActivity: (entries: ActivityEntry[]) => void;
  clearActivityEntries: () => void;
  /** Scoped clear — removes only entries for one connection (matched by
   *  `conn_key`, falling back to `conn_id` for entries logged before that
   *  field existed). Both omitted clears everything. */
  clearActivityEntriesFor: (connKey?: string, connId?: string) => void;

  /** The entry shown in the (singleton) Activity details tab. Tagged with its
   *  connection so a tab on connection A never shows B's entry. */
  activityDetail: { conn_id: string; entry: ActivityEntry } | null;
  setActivityDetail: (
    d: { conn_id: string; entry: ActivityEntry } | null,
  ) => void;

  /** Saved connection params per connection id (recents), includes `kind`. */
  recentParams: Record<string, SavedConnParams>;
  pushRecentParams: (connId: string, params: SavedConnParams) => void;
  /** Locally saved connections keyed by display name. Metadata lives in an
   *  app-data JSON file and passwords in the encrypted secret store (see
   *  `src-tauri/src/secret_store`); this map is the in-memory
   *  hydration of both, populated by `hydrateSavedLocal`. Each entry
   *  carries a `kind` (`SavedDbKind`) so it reopens correctly. */
  savedLocal: Record<string, SavedConnParams>;
  /** True once `hydrateSavedLocal` has filled `savedLocal`. Until then a
   *  `saved:<id>` key can't be checked against the saved entries. */
  savedLocalLoaded: boolean;
  /** Load saved connections (+ their passwords) from the backend, migrating
   *  any pre-keychain `localStorage` data on first run. Call once at
   *  startup. No-op in web mode. */
  hydrateSavedLocal: () => Promise<void>;
  /** Save a local connection (any kind). */
  saveLocal: (name: string, params: SavedConnParams) => Promise<void>;
  /** Rename/update a saved local connection. */
  updateSavedLocal: (
    oldName: string,
    name: string,
    params: SavedConnParams,
  ) => Promise<void>;
  /** Delete a saved local connection. */
  deleteSavedLocal: (name: string) => Promise<void>;
  /** Pinned ids: 'local:<id>' for a saved entry (see `savedPinId`; the web
   *  build has no ids and pins 'local:<name>'), or a retired
   *  'srv:<profile>:<conn>' ('pg.pinIds'). */
  pins: string[];
  togglePin: (id: string) => void;
  /** Opens the home connection form on step two with these values. `edit`
   *  makes Save update that saved entry; `n` makes a repeat request count. */
  landingForm: {
    kind: SavedDbKind;
    params: SavedConnParams;
    n: number;
    edit?: LandingEditTarget;
  } | null;
  requestLandingForm: (
    kind: SavedDbKind,
    params: SavedConnParams,
    edit?: LandingEditTarget,
  ) => void;
  clearLandingForm: () => void;
  /** Global Postgres connect-in-flight flag (survives page switches). */
  pgConnecting: boolean;
  setPgConnecting: (v: boolean) => void;
  mysqlConnecting: boolean;
  setMysqlConnecting: (v: boolean) => void;
  /** Global MongoDB connect-in-flight flag (survives page switches). */
  mongoConnecting: boolean;
  setMongoConnecting: (v: boolean) => void;

  /** Command palette open state. */
  commandPaletteOpen: boolean;
  setCommandPaletteOpen: (open: boolean) => void;

  /** App settings dialog open state. */
  settingsOpen: boolean;
  /** The section Settings opens at when asked for one (spec 0031 AC-9),
   *  null for the last one shown. Cleared on close. */
  settingsSection: string | null;
  setSettingsOpen: (open: boolean, section?: string) => void;

  /** Id of the connection the disconnect-confirm dialog is asking about, or
   *  null when closed. Shared state (not per-`DisconnectDbBtn`-instance
   *  local state) so any trigger — the tab-strip icon, the action bar, or
   *  the command palette's "Disconnect" commands — opens the same singleton
   *  dialog (`DisconnectDialog`, mounted once in `Studio`). */
  disconnectPendingId: string | null;
  setDisconnectPendingId: (id: string | null) => void;

  /** The table the import dialog (spec 0008) is aimed at, or null when it is
   *  closed. Shared state so the action bar and the sidebar open the same
   *  singleton dialog (`ImportDialog`, mounted once in `Studio`). */
  importTarget: ImportTarget | null;
  openImport: (target: ImportTarget) => void;
  closeImport: () => void;

  /** Saved queries and snippets, global to every connection. Loaded once at
   *  startup; every change rewrites the whole stored file. */
  library: LibraryItem[];
  /** True once the starter snippets were added. */
  librarySeeded: boolean;
  loadLibrary: () => Promise<void>;
  addLibraryItem: (draft: LibraryDraft) => Promise<LibraryResult>;
  updateLibraryItem: (
    id: string,
    draft: LibraryDraft,
  ) => Promise<LibraryResult>;
  deleteLibraryItem: (id: string) => Promise<boolean>;
  importLibrary: (text: string) => Promise<ImportSummary | null>;

  /** The Drop, Duplicate or Grants dialog's target, or null when closed.
   *  Mounted once in `Studio` (`TableDialogsHost`); the sidebar and the
   *  diagram both open it here. */
  tableDialog: TableDialogTarget | null;
  /** A Drop or Duplicate is running: a new target is ignored until it ends. */
  tableDialogBusy: boolean;
  openTableDialog: (target: TableDialogTarget) => void;
  closeTableDialog: () => void;
  setTableDialogBusy: (busy: boolean) => void;
  /** The latest Drop or Duplicate per connection, for the sidebar to reload
   *  the node that held the table. */
  catalogChanges: Record<string, CatalogChange>;
  noteCatalogChange: (
    connId: string,
    change: Omit<CatalogChange, "seq">,
  ) => void;

  /** A newer release than the running version, once the background/on-demand
   *  check (`src/features/updater/update-check.ts`) finds one — null while
   *  unchecked, up to date, or the check failed. The downloaded package
   *  itself lives in Rust (`src-tauri/src/updater.rs`), never here. */
  updateInfo: { version: string; body: string | null } | null;
  setUpdateInfo: (
    info: { version: string; body: string | null } | null,
  ) => void;
  /** Where the update is in its life; only meaningful while `updateInfo` is
   *  set. Never persisted — a relaunch starts over at "available". */
  updatePhase: UpdatePhase;
  setUpdatePhase: (phase: UpdatePhase) => void;
  /** Bytes received so far while `updatePhase` is "downloading"; `total` is
   *  null when the server did not send a length. */
  updateProgress: { downloaded: number; total: number | null } | null;
  setUpdateProgress: (
    progress: { downloaded: number; total: number | null } | null,
  ) => void;
  /** Why the last download or install failed, shown with a Retry button. */
  updateError: string | null;
  setUpdateError: (error: string | null) => void;
  /** The update dialog's open state — shown from the title-bar badge or the
   *  Help menu's "Check for Updates…". */
  updateDialogOpen: boolean;
  setUpdateDialogOpen: (open: boolean) => void;

  /** User-customizable trigger prefixes for the command palette's quick-open
   *  sub-modes (Settings → Command Palette). `>` (app commands) is fixed and
   *  not part of this — these four are the only ones a user can rename. */
  paletteKeywords: PaletteKeywords;
  /** Set one keyword; empty/duplicate/`>`-colliding values are rejected by
   *  the caller (the settings UI), not here — this just persists a valid one. */
  setPaletteKeyword: (key: keyof PaletteKeywords, value: string) => void;
  resetPaletteKeywords: () => void;

  /** User-customizable keyboard shortcuts (Settings → Shortcuts), keyed by
   *  `ShortcutAction.id` from `shortcut-registry.ts`. Sparse: a missing key
   *  falls back to that action's registry default at lookup time
   *  (`useAppShortcut`) — unlike `paletteKeywords`, no special rehydrate
   *  merge is needed since there's no fixed shape to fall out of sync with. */
  shortcutOverrides: Partial<Record<string, ShortcutBinding>>;
  setShortcutOverride: (id: string, binding: ShortcutBinding) => void;
  resetShortcut: (id: string) => void;
  resetAllShortcuts: () => void;

  /** Query-editor zoom (Cmd/Ctrl +/-/0) in px at 100% scale, default 13
   *  (`text-body`). Applied in rem, so the app-wide Scaling setting
   *  multiplies it. */
  editorFontSize: number;
  setEditorFontSize: (px: number) => void;

  /** `sql-formatter` options exposed in Settings → SQL Format (the "Format"
   *  toolbar button previously always used a fixed `preserve`/2-space
   *  style) — flat scalar fields, not a settings object, so there's no
   *  fixed shape to fall out of sync with on rehydrate (same reasoning as
   *  `editorFontSize` above, unlike `paletteKeywords`). */
  sqlFormatKeywordCase: "preserve" | "upper" | "lower";
  setSqlFormatKeywordCase: (c: "preserve" | "upper" | "lower") => void;
  sqlFormatIndentWidth: number;
  setSqlFormatIndentWidth: (n: number) => void;

  /** How many preview queries one builder refresh runs at a time, app wide
   *  (1 to 8). */
  previewConcurrency: number;
  setPreviewConcurrency: (n: number) => void;

  /** Delimited-list builder dialog's last-used settings (Settings aren't
   *  exposed separately — the dialog itself is the only editor, same as
   *  `paletteKeywords`/`shortcutOverrides` above). */
  delimitedListSettings: DelimitedListSettings;
  setDelimitedListSettings: (s: DelimitedListSettings) => void;

  // ---- Split-view drag-to-split (ephemeral, session/UI-only — never
  // persisted; see partialize in store.ts) --------------------------------
  /** The tab currently being dragged, if any. `sourcePaneId` is where the
   *  drag started — informational only; the store always looks up a tab's
   *  CURRENT owner pane fresh on every move/drop. */
  dragTab: { connId: string; sourcePaneId: string; tab: StudioTab } | null;
  setDragTab: (v: StudioStore["dragTab"]) => void;
  /** Live cursor position while dragging, for the floating ghost chip. */
  dragPointer: { x: number; y: number } | null;
  setDragPointer: (v: StudioStore["dragPointer"]) => void;
  /** Where a drag is currently hovering: a specific pane, and which edge
   *  (split) or "center" (plain move, no split) it would land on if
   *  dropped now. Drives the pane edge/center highlight overlay. */
  dropTarget: {
    paneId: string;
    edge: "left" | "right" | "top" | "bottom" | "center";
  } | null;
  setDropTarget: (v: StudioStore["dropTarget"]) => void;

  // Per-connection workspaces (tabs)
  workspaces: Record<string, WorkspaceTabs>;
  openTable: (
    connId: string,
    name: string,
    initialFilters?: GridFilter[],
    database?: string,
    schema?: string,
  ) => void;
  openStructure: (
    connId: string,
    name: string,
    database?: string,
    schema?: string,
  ) => void;
  /** `seedFilePath`, when given, marks `seedText` as loaded from that real
   *  file (openFileTab) — the tab starts clean (not dirty) and shows its
   *  name, instead of treating the seed as unsaved new work. `paneId`,
   *  when given, opens (and focuses) that exact pane instead of whichever
   *  pane is currently focused — used when the action was triggered from a
   *  specific pane's own tab strip (see `PaneView`'s `LeafPaneView`). */
  openSql: (
    connId: string,
    seedText?: string,
    seedFilePath?: string,
    paneId?: string,
    target?: SqlTarget,
    runOnOpen?: boolean,
  ) => void;
  /** `target` presets the tab's database and schema pickers. */
  openNewTable: (connId: string, paneId?: string, target?: SqlTarget) => void;
  /** Open (or focus — it is a singleton per connection) the Activity tab. */
  openActivityTab: (connId: string) => void;
  /** Open (or focus — it is a singleton per connection) the Users & Privileges tab. */
  openRolesTab: (connId: string) => void;
  /** Open (or focus — it is a singleton per connection) the server monitor. */
  openMonitor: (connId: string) => void;
  /** The server monitor's settings per open connection, keyed by `conn_id`.
   *  Filed into the snapshot under `stableConnKey`. Absent = defaults. */
  monitorSettings: Record<string, MonitorSettings>;
  setMonitorSettings: (connId: string, patch: Partial<MonitorSettings>) => void;
  /** MySQL connections whose sidebar shows the system databases, keyed by
   *  `conn_id` (spec 0025 AC-6). Filed into the snapshot under
   *  `stableConnKey`. Absent = hidden. */
  showSystemDatabases: Record<string, true>;
  setShowSystemDatabases: (connId: string, show: boolean) => void;
  /** Open a new compare tab, its left side prefilled when given. */
  openCompare: (connId: string, left?: TableRef) => void;
  /** Open (or focus) the relation diagram tab of one database and schema.
   *  `focusTable` centers the diagram on that table and selects it. */
  openRelationDiagram: (
    connId: string,
    opts?: { database?: string; schema?: string; focusTable?: string },
  ) => void;
  /** Point diagram tab `id` at another database and schema in one update,
   *  or focus the tab that already shows them. */
  setRelationDiagramTarget: (
    connId: string,
    id: number,
    target: { database?: string; schema?: string },
  ) => void;
  /** Live diagram layouts per open connection, keyed by `conn_id`. Filed
   *  into the snapshot under `stableConnKey`, never by `conn_id`. */
  relationLayouts: Record<string, RelationLayouts>;
  /** Save one diagram's positions, or clear them with null. */
  setRelationLayout: (
    connId: string,
    key: string,
    positions: Record<string, XY> | null,
  ) => void;
  /** Compare tab setups keyed by tab key. */
  compareTabs: Record<string, CompareSetup>;
  setCompareSetup: (key: string, setup: CompareSetup) => void;
  /** Open a new aggregation builder tab on one collection, starting with a
   *  `$match` card holding `seedMatch` when given, or with `init` (cards
   *  read from text, the file they came from). */
  openAggregation: (
    connId: string,
    database: string,
    collection: string,
    seedMatch?: string | null,
    init?: Partial<AggregationSetup>,
  ) => void;
  /** Aggregation builder setups keyed by tab key. */
  aggregationTabs: Record<string, AggregationSetup>;
  setAggregationSetup: (key: string, setup: AggregationSetup) => void;
  /** Point builder tab `id` at another database and collection, with an
   *  empty pipeline and the same preview settings. */
  setAggregationCollection: (
    connId: string,
    id: number,
    database: string,
    collection: string,
  ) => void;
  /** Open a new query builder tab; `init` sets its database, schema and
   *  cards, an empty FROM card when it names none. */
  openQueryBuilder: (connId: string, init?: Partial<QueryBuilderSetup>) => void;
  /** Query builder setups keyed by tab key. */
  queryBuilderTabs: Record<string, QueryBuilderSetup>;
  setQueryBuilderSetup: (key: string, setup: QueryBuilderSetup) => void;
  /** Open a MongoDB collection tab (data view). */
  openMongo: (
    connId: string,
    database: string,
    collection: string,
    initialFilter?: string,
  ) => void;
  /** Open a MongoDB console tab for the given connection & database.
   *  `seedText`, when given, becomes the new console's initial script —
   *  mirrors `openSql`'s seed mechanism (e.g. opening a picked .js file).
   *  `seedFilePath` — see `openSql`'s doc. `paneId` — see `openSql`'s doc. */
  openMongoConsole: (
    connId: string,
    database: string,
    seedText?: string,
    seedFilePath?: string,
    paneId?: string,
    runOnOpen?: boolean,
  ) => void;
  /** Select `tab` within pane `paneId`, and focus that pane. */
  selectTab: (connId: string, paneId: string, tab: StudioTab) => void;
  /** Focus the tab of `connId` already tied to the file at `path`. Returns
   *  false when no tab holds it, so the caller opens a new one. */
  focusFileTab: (connId: string, path: string) => boolean;
  /** Marks the editor tab `key` as the assistant's agent tab for its
   *  connection, or (with null) makes it a normal editor tab again. */
  setAgentOwner: (connId: string, key: string, owner: string | null) => void;
  closeTab: (connId: string, tab: StudioTab) => void;
  /** Move `tab` so it ends up at index `toIndex` of pane `toPaneId`'s strip
   *  — same-pane reorder, or a cross-pane relocate (tab moves OUT of its
   *  current pane, never mirrored). */
  movePaneTab: (
    connId: string,
    tab: StudioTab,
    toPaneId: string,
    toIndex: number,
  ) => void;
  /** Split pane `targetPaneId` on `edge`, moving `tab` (out of wherever it
   *  currently lives) into a brand-new leaf on that side. */
  splitPane: (
    connId: string,
    targetPaneId: string,
    tab: StudioTab,
    edge: "left" | "right" | "top" | "bottom",
  ) => void;
  /** Mark `paneId` as the focused pane (mirrors its active tab into
   *  `active`). Fired on click/select-tab/other interaction inside a pane. */
  focusPane: (connId: string, paneId: string) => void;
  /** Persist a completed resize of split `splitId`'s children (percentages,
   *  same order as its children). Session-only, like the rest of `tabs`. */
  resizeSplit: (connId: string, splitId: string, sizes: number[]) => void;
  closeAllTabs: (connId: string) => void;
  closeToLeft: (connId: string, tab: StudioTab) => void;
  closeToRight: (connId: string, tab: StudioTab) => void;
  setPaneMode: (connId: string, tabKey: string, mode: PaneMode) => void;
}
