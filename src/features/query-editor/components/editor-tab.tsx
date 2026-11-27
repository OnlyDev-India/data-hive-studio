import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { recordRunOutcome } from "@/shared/components/query-editor/handles";
import { askAssistant } from "@/shared/components/query-editor/assistant-requests";
import { isTauri } from "@/shared/lib/runtime";
import { save as saveDialog } from "@tauri-apps/plugin-dialog";
import {
  ChevronDown,
  Layers,
  ListTree,
  Loader2,
  Play,
  Square,
  X,
} from "lucide-react";
import type { Completion } from "@codemirror/autocomplete";
import { format as formatSql } from "sql-formatter";
import { Badge } from "@/shared/components/ui/badge";
import { Button } from "@/shared/components/ui/button";
import {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from "@/shared/components/ui/tooltip";
import {
  ResizableHandle,
  ResizablePanel,
  ResizablePanelGroup,
} from "@/shared/components/ui/resizable";
import { basename, cn, statementRanges } from "@/shared/lib/utils";
import {
  QueryResultsGrid,
  type QueryResultEditableSource,
} from "@/shared/components/data-grid/query-results-grid";
import { singleTableSelect } from "@/shared/components/query-editor/sql-editable";
import { singleCollectionQuery } from "@/shared/components/query-editor/mongo-editable";
import {
  canCancelRun,
  canExplain,
  canExplainAnalyze,
  isMysqlKind,
  cancelRun,
  createRowAccumulator,
  catalogOverview,
  listDatabases,
  listSchemaObjects,
  listSchemasIn,
  runMongoStream,
  runSqlStream,
  tableSchema,
  writeFile,
  resultRowCount,
  type MongoRunResult,
  type QueryResult,
} from "@/shared/api";
import { pickSqlFile, pickSqlSavePath } from "@/shared/lib/platform";
import { useStudioStore } from "@/shared/store";
import {
  QueryEditor,
  type QueryEditorHandle,
} from "@/shared/components/query-editor";
import { EditorRunToolbar } from "./editor-run-toolbar";
import { useAssistantBridge } from "../lib/use-assistant-bridge";
import { useAgentTab, type AgentRunner } from "../lib/use-agent-tab";
import type { AgentRunRequest } from "@/shared/components/query-editor/agent-runs";
import {
  AssistantSlot,
  assistantAvailable,
} from "@/shared/components/assistant-slot";
import { FileBreadcrumb, useEditorScrolled } from "./file-breadcrumb";
import type { ConfirmItem } from "@/shared/components/write-confirm-dialog";
import { useWriteConfirm } from "@/shared/hooks/use-write-confirm";
import { useBottomPanelSize } from "@/shared/hooks/use-bottom-panel-size";
import { useSqlRunGate } from "@/shared/hooks/use-sql-run-gate";
import {
  isSchemaDdl,
  isWriteMongo,
  isWriteSql,
  looksLikeMongoWrite,
} from "@/shared/lib/write-detect";
import { compressSql } from "../lib/compress-sql";
import { usePlanTabs } from "../lib/use-plan-tabs";
import { isPlanStale, PlanView } from "@/shared/components/plan-view";
import {
  MONGO_WRITE_NOTE,
  MONITOR_STOP_NOTE,
  stoppedStatusLine,
  WINDING_DOWN_NOTE,
} from "../lib/stopped-status";

/** A single failed-statement marker pushed to the editor via `setErrors`. */
type ErrorRange = { from: number; to: number; message: string };

/** Tracks which result-tab ids currently have a failed statement, and keeps
 *  the editor's inline diagnostics in sync as that changes. Shared between
 *  the SQL and Mongo bodies below — both run a BATCH of statements at once
 *  (run_all/run_target can fire several), so one statement's success must
 *  never wipe out another's still-pending error marker; only clearing the
 *  whole map (a fresh run, or the text changing) resets it. */
/** The app wide assistant's actions on an editor tab (spec 0029 AC-32):
 *  Cmd+K and Explain with AI. The web build has no assistant. */
function editorAssistant(tab_key: string) {
  if (!isTauri()) return undefined;
  return {
    ask: (request: string) => askAssistant("cmdk", tab_key, request),
    explain: () => askAssistant("explain", tab_key),
  };
}

/** Fix with AI on a failed run's banner, desktop only. */
function fixWithAi(tab_key: string): (() => void) | undefined {
  if (!isTauri()) return undefined;
  return () => void askAssistant("fix", tab_key);
}

function useErrorRanges(editorRef: React.RefObject<QueryEditorHandle | null>) {
  const ranges = useRef(new Map<number, ErrorRange>());
  const sync = useCallback(() => {
    editorRef.current?.setErrors(Array.from(ranges.current.values()));
  }, [editorRef]);
  return { ranges, sync };
}

/** `db.table` (or just `table`, or `schema.table` when the query itself was
 *  schema-qualified) when a SQL statement clearly targets one table, for the
 *  result tab's own label — a cheap, synchronous, best-effort read of the
 *  text alone (no schema round trip), so a freshly-created tab shows
 *  something meaningful immediately instead of a generic "Query N". `null`
 *  when nothing recognizable was found, so the caller can fall back. */
function deriveSqlTabLabel(
  text: string,
  database: string | undefined,
): string | null {
  const table =
    singleTableSelect(text)?.table ??
    /^\s*(?:insert\s+into|update|delete\s+from)\s+("?[A-Za-z_][\w$]*"?(?:\."?[A-Za-z_][\w$]*"?)?)/i
      .exec(text)?.[1]
      ?.replaceAll('"', "");
  if (!table) return null;
  return table.includes(".")
    ? table
    : database
      ? `${database}.${table}`
      : table;
}

/** Same idea as {@link deriveSqlTabLabel}, for a Mongo console command —
 *  `db.<collection>.<anything>(` names its collection regardless of which
 *  method, so this doesn't need `mongo-editable.ts`'s narrower
 *  editability-focused detection. */
function deriveMongoTabLabel(text: string, database: string): string | null {
  const collection = /^\s*db\.([A-Za-z_$][\w$]*)\./.exec(text)?.[1];
  return collection ? `${database}.${collection}` : null;
}

/** One row of the result strip, normalized across SQL's and Mongo's own
 *  entry shapes — just enough for the tab strip to render without caring
 *  which kind of editor it's showing. */
interface ResultTabSummary {
  id: number;
  label: string;
  running: boolean;
  has_error: boolean;
  /** The user stopped this run: a neutral dot, not the error color. */
  stopped?: boolean;
  /** A Plan tab rather than a result: shows a small tree icon. */
  plan?: boolean;
}

/** The result-tab strip: a colored status dot, a truncated label, and a
 *  close button — identical chrome for both SQL and Mongo, which otherwise
 *  differ in what a "result" even contains. */
/** The result-tab strip: a leading toggle for whether every run opens its
 *  own tab, then a row of pill-shaped tabs (status dot, truncated label,
 *  close button) — identical chrome for both SQL and Mongo, which otherwise
 *  differ in what a "result" even contains. Always rendered, even with no
 *  tabs yet, so the panel is never a bare box and the toggle is reachable
 *  before the first run. */
export function ResultTabStrip({
  items,
  active_id,
  on_select,
  on_close,
  keep_all_tabs,
  on_toggle_keep_all_tabs,
  on_hide,
}: {
  items: ResultTabSummary[];
  active_id: number | null;
  on_select: (id: number) => void;
  on_close: (id: number) => void;
  /** ON: every run opens a fresh tab. OFF: repeat single-statement runs
   *  reuse one tab instead of piling up new ones. */
  keep_all_tabs: boolean;
  on_toggle_keep_all_tabs: () => void;
  /** Hides the whole results panel (the title bar's bottom panel toggle,
   *  from inside the panel). Omitted = no button. */
  on_hide?: () => void;
}) {
  return (
    <TooltipProvider delay={500}>
      <div className="bg-background flex shrink-0 items-center gap-1 border-b px-1.5 py-1">
        <Tooltip>
          <TooltipTrigger
            render={
              <Button
                variant="ghost"
                size="iconXs"
                aria-label={
                  keep_all_tabs ? "New tab per run: on" : "New tab per run: off"
                }
                className={cn(
                  "shrink-0",
                  keep_all_tabs && "bg-muted text-foreground",
                )}
                onClick={on_toggle_keep_all_tabs}
              />
            }
          >
            <Layers className="size-3.5" />
          </TooltipTrigger>
          <TooltipContent side="top">
            {keep_all_tabs
              ? "New tab per run — click to reuse one tab instead"
              : "Reusing one tab per run — click for a new tab every time"}
          </TooltipContent>
        </Tooltip>
        <div className="bg-border h-4 w-px shrink-0" />
        <div className="flex min-w-0 flex-1 scrollbar-none items-center gap-1 overflow-x-auto">
          {items.map((item) => (
            <div
              key={item.id}
              role="button"
              tabIndex={0}
              onClick={() => on_select(item.id)}
              className={cn(
                "rounded-control text-body flex max-w-56 min-w-0 shrink-0 cursor-pointer items-center gap-1.5 px-2.5 py-1 whitespace-nowrap select-none",
                item.id === active_id
                  ? "bg-muted text-foreground"
                  : "text-muted-foreground hover:bg-muted/50 hover:text-foreground",
              )}
            >
              {item.running ? (
                <span className="bg-primary size-1.5 shrink-0 animate-pulse rounded-full" />
              ) : item.stopped ? (
                <span className="bg-muted-foreground size-1.5 shrink-0 rounded-full" />
              ) : item.has_error ? (
                <span className="bg-destructive size-1.5 shrink-0 rounded-full" />
              ) : (
                <span className="bg-success size-1.5 shrink-0 rounded-full" />
              )}
              {item.plan && <ListTree className="size-3 shrink-0" />}
              <span className="truncate">{item.label}</span>
              <Button
                variant="ghost"
                size="iconXs"
                className="-mr-1 ml-0.5 size-4 opacity-60 hover:opacity-100"
                aria-label="Close result tab"
                onClick={(e) => {
                  e.stopPropagation();
                  on_close(item.id);
                }}
              >
                <X className="size-3" />
              </Button>
            </div>
          ))}
        </div>
        {on_hide && (
          <Button
            variant="ghost"
            size="iconXs"
            className="shrink-0"
            aria-label="Hide results panel"
            title="Hide results panel"
            onClick={on_hide}
          >
            <ChevronDown className="size-3.5" />
          </Button>
        )}
      </div>
    </TooltipProvider>
  );
}

/** Unsaved-text tracking shared by both bodies: `is_dirty` compares the
 *  live text against whatever was last saved (or, for a seed handed over
 *  from a real file via openFileTab, the seed itself — see the
 *  `seedFilePaths` check below). Like VS Code, `save` writes straight back
 *  to `file_path` once the tab is tied to a file, and only calls the
 *  kind-specific `pick_path` save dialog for a tab that has never been
 *  saved. `open` is the toolbar's "Open" button: loads a picked file
 *  straight into THIS tab (replacing its text) rather than opening a new
 *  one — for that, see `openFileTab` in workspace.tsx instead. */
export function useUnsavedQueryTracking(
  tab_key: string,
  text: string,
  set_text: (v: string) => void,
  pick_path: () => Promise<string | null>,
) {
  const [saved_baseline, setSavedBaseline] = useState(() => {
    const s = useStudioStore.getState();
    return s.seedFilePaths[tab_key] !== undefined
      ? (s.sqlSeeds[tab_key] ?? "")
      : "";
  });
  const [file_path, setFilePath] = useState<string | null>(
    () => useStudioStore.getState().seedFilePaths[tab_key] ?? null,
  );
  const file_name = file_path ? basename(file_path) : null;
  // Mirrored into the store so a reconnect restores the tab still tied to
  // its file, and so opening the same file again finds this tab.
  const tie_to_file = useCallback(
    (path: string) => {
      setFilePath(path);
      useStudioStore.getState().setSeedFilePath(tab_key, path);
    },
    [tab_key],
  );
  const is_dirty = text.trim().length > 0 && text !== saved_baseline;
  // `save` always writes the LATEST text even if a stale closure fires
  // after a fast edit — mirrors the pre-merge components' own ref pattern.
  const text_ref = useRef(text);
  useEffect(() => {
    text_ref.current = text;
  });
  const save = useCallback(async (): Promise<boolean> => {
    const path = file_path ?? (await pick_path());
    if (!path) return false;
    const saved_text = text_ref.current;
    try {
      await writeFile(path, Array.from(new TextEncoder().encode(saved_text)));
    } catch (e) {
      useStudioStore.getState().pushNotification({
        kind: "error",
        title: "Could not save file",
        detail: String(e),
      });
      return false;
    }
    setSavedBaseline(saved_text);
    tie_to_file(path);
    return true;
  }, [file_path, pick_path, tie_to_file]);
  const open = useCallback(async () => {
    try {
      const file = await pickSqlFile();
      if (!file) return;
      set_text(file.text);
      setSavedBaseline(file.text);
      tie_to_file(file.path);
    } catch (e) {
      useStudioStore.getState().pushNotification({
        kind: "error",
        title: "Could not open file",
        detail: String(e),
      });
    }
  }, [set_text, tie_to_file]);
  return { is_dirty, file_path, file_name, save, open };
}

/** What Stop needs to know about one result tab of either editor kind. */
interface StoppableRun {
  id: number;
  running: boolean;
  /** Set only when Stop can reach the run (see `canCancelRun`). */
  run_id: string | null;
  /** Stop was pressed and the database has not confirmed yet. */
  stopping: boolean;
}

/** The toolbar's Stop for one editor: which runs it can end, whether Stop was
 *  already pressed for all of them, and the handler. A run's own result
 *  usually lands first and marks its tab stopped; the cancel outcome only
 *  adds the "still winding down" note. `patch_run` must apply only while the
 *  tab still belongs to `run_id`, so a late outcome never touches a newer run
 *  in a reused tab. */
export function useStopRuns(
  conn_id: string,
  items: StoppableRun[],
  patch_run: (
    id: number,
    run_id: string,
    patch: { stopping?: boolean; winding_down?: boolean },
  ) => void,
) {
  const stoppable = items.filter((t) => t.running && t.run_id);
  const stop_one = useCallback(
    (t: StoppableRun) => {
      const run_id = t.run_id;
      if (!run_id || t.stopping) return;
      patch_run(t.id, run_id, { stopping: true });
      cancelRun(conn_id, run_id)
        .then((outcome) => {
          if (outcome.state === "winding_down")
            patch_run(t.id, run_id, { winding_down: true });
        })
        .catch((e) => {
          patch_run(t.id, run_id, { stopping: false });
          useStudioStore.getState().pushNotification({
            kind: "error",
            title: "Could not stop the query",
            detail: String(e),
          });
        });
    },
    [conn_id, patch_run],
  );
  const stop_all = useCallback(() => {
    for (const t of stoppable) stop_one(t);
  }, [stoppable, stop_one]);
  // The result pane's own Stop: ends just the run on screen.
  const stop_run = useCallback(
    (id: number) => {
      const t = stoppable.find((r) => r.id === id);
      if (t) stop_one(t);
    },
    [stoppable, stop_one],
  );
  return {
    running_count: stoppable.length,
    stop_pending: stoppable.every((t) => t.stopping),
    stop_all,
    stop_run,
  };
}

// ---- SQL --------------------------------------------------------------

interface SqlResultTab {
  id: number;
  label: string;
  result: QueryResult | null;
  running: boolean;
  /** The exact statement text that produced (or is producing) `result` —
   *  shown in the result's own Query view and used to detect whether it's a
   *  single-table SELECT eligible for editing. */
  sql: string;
  /** Id of the run that produced (or is producing) `result`, set only when
   *  Stop can reach it. Kept after the run ends so a late cancel outcome can
   *  tell whether it still belongs to this tab's current run. */
  run_id: string | null;
  /** Stop was pressed and the database has not confirmed yet. */
  stopping: boolean;
  /** The user stopped this run: the tab shows Stopped (not an error) and
   *  keeps the rows that had already arrived. */
  stopped: boolean;
  /** The database did not confirm the cancel within 3 seconds, so the tab
   *  freed up anyway and it may still be winding the query down. */
  winding_down: boolean;
  /** `performance.now()` when the current run began, for the loading timer. */
  started_at?: number;
  /** Set while a grid Refresh reruns this tab: the old rows stay on show. */
  refresh?: { previous: QueryResult; started_at: number } | null;
}

/** Completion hints shared by EVERY SQL tab in the session, keyed by
 *  `${connId} ${table}` — a second tab (or reopening one) costs zero
 *  table_schema round trips. */
const sharedCompletionCache = new Map<string, Completion[]>();

function SqlEditorBody({
  conn_id,
  tab_key,
  tables,
  on_modified,
  on_schema_modified,
  on_open_in_builder,
}: {
  conn_id: string;
  tab_key: string;
  tables?: string[];
  on_modified?: () => void;
  /** Called (in addition to `on_modified`) specifically when the executed
   *  statement was schema-changing DDL — refreshes open table tabs' data
   *  AND schema, not just the sidebar's table list. */
  on_schema_modified?: () => void;
  /** Opens the selection, or the whole text, in the query builder, on
   *  this tab's database and schema (undefined = the connection's own). */
  on_open_in_builder?: (
    text: string,
    database: string | undefined,
    schema: string | undefined,
  ) => void;
}) {
  // Seed text handed over by other features (e.g. "open edits in SQL editor"):
  // openSql(connId, text) stashes it under this tab's key; read it once here.
  // The store entry itself is removed when the tab closes.
  const [sql, setSqlRaw] = useState(
    () => useStudioStore.getState().sqlSeeds[tab_key] ?? "",
  );
  const editorRef = useRef<QueryEditorHandle>(null);
  const assistant = useAssistantBridge(tab_key, editorRef);
  const { ranges: error_ranges, sync: sync_errors } = useErrorRanges(editorRef);
  // Drives the run-target button wording ("Run selection" vs. "Run query"
  // at the cursor) — see QueryEditorProps.onSelectionChange.
  const [has_selection, setHasSelection] = useState(false);
  // Toolbar toggle: turns off the live syntax/unknown-table linter (run
  // errors still show regardless — a separate mechanism, see `setErrors`).
  // Sometimes wanted when writing SQL against tables the app hasn't learned
  // about yet (e.g. right after a bulk DDL run) that would otherwise flag
  // everything as "unknown".
  const [lint_enabled, setLintEnabled] = useState(true);
  // Toolbar toggle: the column name drawn in front of each INSERT value
  // (purely visual — see `insert-column-labels.ts`). Per tab, resets to on
  // when the tab is reopened, same as `lint_enabled`.
  const [insert_labels_enabled, setInsertLabelsEnabled] = useState(true);

  // Bind values, then the write confirm, shared with the query builder
  // (`useSqlRunGate`). `run_all` and `run_target` simply `await` it.
  const {
    binds: resolve_bind_variables,
    confirm: confirm_if_dangerous,
    ask: ask_write_confirm,
    read_only: is_read_only,
    dialogs: run_gate_dialogs,
  } = useSqlRunGate(conn_id);

  // ---- Target database. Every kind but SQLite (single-file, no such
  // concept within one connection) supports switching it — including a
  // MongoDB connection's SQL tab (Phase-4 SQL-on-Mongo translates the
  // query, but still targets a real database — same `database` param
  // `run_sql` already takes for Postgres). The Mongo CONSOLE tab
  // (`MongoEditorBody` below) is separate and has its own `db` state; this
  // is specifically the plain "SQL" tab kind, usable against either
  // dialect. Defaults to the connection's own primary database; every run
  // targets whichever database is currently selected.
  const conn = useStudioStore((s) => s.open.find((c) => c.id === conn_id));
  const is_pg = conn?.kind === "postgres";
  // MySQL and MariaDB follow the server the connection detected, not the
  // picker entry (spec 0025 AC-2, AC-9).
  const mysql_flavor = isMysqlKind(conn?.kind)
    ? (conn?.server?.flavor ?? conn?.kind)
    : undefined;
  const supports_multi_db = conn?.kind !== "sqlite";
  // The assistant writes in the connection's own language, so a Mongo
  // connection gets it in the shell console, not in this SQL tab.
  const assistant_enabled =
    assistantAvailable() &&
    conn?.kind !== "mongodb" &&
    conn?.kind !== "documentdb";
  const recent_params = useStudioStore((s) => s.recentParams[conn_id]);
  const own_database = recent_params?.database ?? conn?.name ?? "";
  // Set when the tab was opened for a database and schema (the query
  // builder's Open in SQL editor).
  const opened_for = useStudioStore((s) => s.sqlTargets[tab_key]);
  const [database, setDatabase] = useState("");
  const [databases, setDatabases] = useState<string[]>([]);
  useEffect(() => {
    if (!supports_multi_db) return;
    let cancelled = false;
    void listDatabases(conn_id)
      .then((list) => {
        if (cancelled) return;
        setDatabases(list);
        setDatabase(opened_for?.database ?? own_database);
      })
      .catch(() => {
        /* picker stays empty — every run just targets the own database */
      });
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- own_database intentionally excluded: derived from the same conn_id, only needs its initial value here
  }, [conn_id, supports_multi_db]);
  const target_database =
    database && database !== own_database ? database : undefined;
  // Bare names resolve in the schema the tab was opened for (Postgres).
  const run_schema = is_pg ? opened_for?.schema : undefined;

  // ---- Known schemas + their table lists (Postgres only) — there's no
  // separate schema PICKER: the user names a non-default schema straight in
  // the query (`public.users`, `otherschema.orders`), and this is what lets
  // the editor still hint/lint those references correctly instead of only
  // ever knowing about the default schema's tables (see
  // `schemaCompletions`'s doc comment for the full reasoning).
  const [known_schemas, setKnownSchemas] = useState<string[]>([]);
  useEffect(() => {
    if (!is_pg || !database) return;
    let cancelled = false;
    void listSchemasIn(
      conn_id,
      database === own_database ? undefined : database,
    )
      .then((list) => {
        if (!cancelled) setKnownSchemas(list);
      })
      .catch(() => {
        /* stays empty — hints just fall back to the `tables` prop below */
      });
    return () => {
      cancelled = true;
    };
  }, [conn_id, is_pg, database, own_database]);

  // Every known schema's table list — cheap (names only), so fetched eagerly
  // for all of them at once rather than waiting on the user to reference one
  // first. Powers the `schema.` → table-name completions.
  const [schema_tables, setSchemaTables] = useState<Record<string, string[]>>(
    {},
  );
  // The database `schema_tables` was loaded for; lint waits until it matches.
  const [schema_tables_db, setSchemaTablesDb] = useState<string | null>(null);
  const schema_tables_cache = useRef(new Map<string, string[]>());
  useEffect(() => {
    if (!is_pg || known_schemas.length === 0) return;
    let cancelled = false;
    const timer = setTimeout(() => {
      void (async () => {
        for (const s of known_schemas) {
          if (cancelled) return;
          const cache_key = `${conn_id} ${database} ${s}`;
          if (schema_tables_cache.current.has(cache_key)) continue;
          try {
            const objects = await listSchemaObjects(
              conn_id,
              s,
              "table",
              target_database,
            );
            schema_tables_cache.current.set(
              cache_key,
              objects.map((o) => o.name),
            );
          } catch {
            schema_tables_cache.current.set(cache_key, []);
          }
        }
        if (cancelled) return;
        const next: Record<string, string[]> = {};
        for (const s of known_schemas) {
          next[s] =
            schema_tables_cache.current.get(`${conn_id} ${database} ${s}`) ??
            [];
        }
        setSchemaTables(next);
        setSchemaTablesDb(database);
      })();
    }, 1500);
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [conn_id, is_pg, database, target_database, known_schemas]);

  // Collection names for the CURRENTLY SELECTED database (MongoDB's SQL tab
  // only — Postgres has its own per-schema fetch above, SQLite has no
  // multi-database concept at all). Without this, switching the toolbar's
  // database dropdown left `tables`/hints/lint pinned to whatever the
  // (primary-database-only) `tables` prop was seeded with, so an unqualified
  // table reference against the NEW database kept linting as "unknown" and
  // vice versa.
  const [mongo_db_tables, setMongoDbTables] = useState<string[]>([]);
  const [mongo_db_tables_db, setMongoDbTablesDb] = useState<string | null>(
    null,
  );
  useEffect(() => {
    if (conn?.kind !== "mongodb" || !database) return;
    let cancelled = false;
    void listSchemaObjects(conn_id, "", "table", target_database)
      .then((objects) => {
        if (cancelled) return;
        setMongoDbTables(objects.map((o) => o.name));
        setMongoDbTablesDb(database);
      })
      .catch(() => {
        /* stays whatever it was — hints/lint just fall back to `tables` below */
      });
    return () => {
      cancelled = true;
    };
  }, [conn_id, conn?.kind, database, target_database]);

  // Bare (unqualified) table names for hints — the UNION across every known
  // schema, not just the default one: `FROM <table>` completions/lint work
  // regardless of which schema a table actually lives in, same as typing no
  // schema at all means "look everywhere" for the real database too. Only
  // once the user types `schema.` does a specific one narrow it down (via
  // `schemaTables` below). A name shared by two schemas just collides into
  // one bare entry — nothing to disambiguate without a real scope, same as
  // any unqualified reference. Falls back to the (primary-database) `tables`
  // prop while `schema_tables` hasn't resolved yet, rather than flashing
  // empty completions/lint for that gap — also the whole story for SQLite,
  // which has no schema concept at all.
  // Memoized: a fresh array every render (this component re-renders on
  // every keystroke) would retrigger the column-completions prefetch
  // effect below on every keystroke too, since it depends on this by
  // reference — see that effect's own comment.
  const effective_tables = useMemo(
    () =>
      is_pg
        ? Object.keys(schema_tables).length > 0
          ? [...new Set(Object.values(schema_tables).flat())]
          : tables
        : conn?.kind === "mongodb"
          ? mongo_db_tables.length > 0
            ? mongo_db_tables
            : tables
          : tables,
    [is_pg, schema_tables, tables, conn?.kind, mongo_db_tables],
  );
  // The fallbacks above are fine for completions but would lint every table
  // outside them as unknown, so name checks wait for the real list.
  const lint_ready = is_pg
    ? schema_tables_db === database
    : conn?.kind === "mongodb"
      ? mongo_db_tables_db === database
      : !target_database;

  const setSql = useCallback(
    (v: string) => {
      const text = v ?? "";
      setSqlRaw(text);
      // Keeps sqlSeeds live (not just the one-shot initial value) so
      // workspace-persistence.ts can snapshot "what the user was typing".
      useStudioStore.getState().updateSqlSeed(tab_key, text);
      if (error_ranges.current.size > 0) {
        error_ranges.current.clear();
        sync_errors();
      }
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps -- error_ranges is a stable ref; see the identical note above `run_query`'s own deps array
    [sync_errors, tab_key, error_ranges.current],
  );
  // Belt-and-suspenders: every consumer below reads THIS, never `sql`
  // directly — guards every `.trim()`/`.slice()` call against ever seeing a
  // non-string value, whatever the actual source of a bad update turns out
  // to be (e.g. dev-mode HMR preserving a stale/mismatched state shape).
  const sql_text = typeof sql === "string" ? sql : String(sql ?? "");
  const format_keyword_case = useStudioStore((s) => s.sqlFormatKeywordCase);
  const format_indent_width = useStudioStore((s) => s.sqlFormatIndentWidth);
  const format_sql = useCallback(() => {
    try {
      setSql(
        formatSql(sql_text, {
          language: is_pg
            ? "postgresql"
            : conn?.kind === "sqlite"
              ? "sqlite"
              : (mysql_flavor ?? "sql"),
          keywordCase: format_keyword_case,
          tabWidth: format_indent_width,
        }),
      );
    } catch {
      // Leave the text untouched — sql-formatter throws on SQL it can't
      // parse (mid-edit, a dialect quirk it doesn't know); silently doing
      // nothing beats replacing a query the user was actively writing.
    }
  }, [
    sql_text,
    is_pg,
    conn,
    mysql_flavor,
    setSql,
    format_keyword_case,
    format_indent_width,
  ]);
  const compress_sql = useCallback(() => {
    setSql(compressSql(sql_text));
  }, [sql_text, setSql]);
  // View toggle: hides the results panel so the editor takes the whole pane
  // — reuses the same "no results yet" full-height layout below rather than
  // a separate rendering path. Shared with the title bar's own bottom-panel
  // toggle (and, for a table/collection tab, the JSON detail panel's same
  // flag) rather than a local `useState` — one open/closed concept for
  // whichever tab is active, not per-tab.
  const {
    panelRef: bottomPanelRef,
    defaultLayout,
    onLayoutChanged,
    defaultSize: bottomDefaultSize,
    bottomPanelOpen,
    openBottomPanel,
    closeBottomPanel: hideBottomPanel,
  } = useBottomPanelSize({
    conn_id,
    tab_key,
    panelIds: ["top-panel", "bottom-panel"],
    storage: localStorage,
  });

  const [tabs, setTabs] = useState<SqlResultTab[]>([]);
  const [active_id, setActiveId] = useState<number | null>(null);
  const next_id = useRef(0);
  const next_label = useRef(1);

  // Column completions per table for the editor: a bare `"table"` key for
  // every table in every known schema (drives plain `table.`/`alias.`
  // completions and field-position suggestions the same way regardless of
  // which schema it actually lives in — see `effective_tables`'s own doc
  // comment for why), PLUS a `"schema.table"` key for each so
  // `schema.table.` completes correctly once the user does name one.
  // SQLite (no `schema_tables` at all) just gets bare keys for the plain
  // `tables` prop, same as before this had any schema awareness.
  const [schema, setSchema] = useState<Record<string, Completion[]>>({});
  // Completion hints per `${connId} ${database} ${schema} ${table}`, shared
  // by EVERY SQL tab in the session — a second tab (or reopening one) costs
  // zero describes. Database/schema are part of the key (not just the
  // table name) so the same-named table in a different database/schema
  // never serves another one's stale column list.
  const schema_cache = useRef(sharedCompletionCache);

  useEffect(() => {
    const targets: { schema: string | undefined; table: string }[] = is_pg
      ? Object.entries(schema_tables).flatMap(([s, ts]) =>
          ts.map((t) => ({ schema: s, table: t })),
        )
      : (effective_tables ?? []).map((t) => ({ schema: undefined, table: t }));
    if (targets.length === 0) return;
    let cancelled = false;
    // BACKGROUND prefetch: strictly SEQUENTIAL with an idle delay. A parallel
    // flood of N describes used to saturate the connection pool and delay the
    // user's first real query (table opens felt stuck behind it).
    const timer = setTimeout(() => {
      void (async () => {
        for (const { schema: s, table: t } of targets) {
          if (cancelled) return;
          const cache_key = `${conn_id} ${target_database ?? ""} ${s ?? ""} ${t}`;
          if (schema_cache.current.has(cache_key)) continue;
          try {
            const described = await tableSchema(conn_id, t, target_database, s);
            schema_cache.current.set(
              cache_key,
              described.columns.map((c) => ({
                label: c.name,
                type: "property",
                detail: c.data_type,
              })),
            );
          } catch {
            // ignore per-table failures; that table just gets no column hints
          }
        }
        if (cancelled) return;
        const next: Record<string, Completion[]> = {};
        for (const { schema: s, table: t } of targets) {
          const cache_key = `${conn_id} ${target_database ?? ""} ${s ?? ""} ${t}`;
          const cols = schema_cache.current.get(cache_key);
          if (!cols) continue;
          // Bare key always (last schema to resolve wins on a name shared
          // across schemas — see `effective_tables`); qualified key too
          // when there's a schema to qualify with.
          next[t] = cols;
          if (s) next[`${s}.${t}`] = cols;
        }
        setSchema(next);
      })();
    }, 1500);
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [conn_id, is_pg, target_database, schema_tables, effective_tables]);

  const add_tab = useCallback((): number => {
    const id = ++next_id.current;
    setTabs((cur) => [
      ...cur,
      {
        id,
        label: `Query ${next_label.current++}`,
        result: null,
        running: false,
        sql: "",
        run_id: null,
        stopping: false,
        stopped: false,
        winding_down: false,
      },
    ]);
    setActiveId(id);
    return id;
  }, []);

  const patch_tab = useCallback((id: number, patch: Partial<SqlResultTab>) => {
    setTabs((cur) => cur.map((t) => (t.id === id ? { ...t, ...patch } : t)));
  }, []);
  // Like `patch_tab`, but only while the tab still belongs to `run_id`: a
  // late Stop outcome must never touch a newer run in a reused tab.
  const patch_run = useCallback(
    (id: number, run_id: string, patch: Partial<SqlResultTab>) => {
      setTabs((cur) =>
        cur.map((t) =>
          t.id === id && t.run_id === run_id ? { ...t, ...patch } : t,
        ),
      );
    },
    [],
  );

  // "New tab per run" (the result strip's leading toggle) — OFF (default)
  // reuses ONE tab across repeat single-statement runs instead of piling up
  // a new one every time; ON always opens a fresh result tab; a run that actually produces more than
  // one statement still gets one tab each — those are genuinely different
  // results, not reruns of the same query.
  const [keep_all_tabs, setKeepAllTabs] = useState(false);
  const reusable_tab_id = useRef<number | null>(null);
  const resolve_tab_id = useCallback(
    (batch_len: number): number => {
      if (keep_all_tabs || batch_len > 1) return add_tab();
      // Nothing marked reusable yet (toggled off just now, or this is the
      // very first run) — reuse whatever tab is already active instead of
      // opening one throwaway tab first, so turning the toggle off takes
      // effect on the very next run, not the one after.
      // A Plan tab (negative id, see `usePlanTabs`) is never a result to reuse.
      const reuse_id =
        reusable_tab_id.current ??
        (active_id !== null && active_id > 0 ? active_id : null);
      if (reuse_id !== null) {
        reusable_tab_id.current = reuse_id;
        setActiveId(reuse_id);
        return reuse_id;
      }
      const id = add_tab();
      reusable_tab_id.current = id;
      return id;
    },
    [keep_all_tabs, add_tab, active_id],
  );

  const close_tab = useCallback((id: number) => {
    if (reusable_tab_id.current === id) reusable_tab_id.current = null;
    setTabs((cur) => {
      const idx = cur.findIndex((t) => t.id === id);
      const nextList = cur.filter((t) => t.id !== id);
      setActiveId((active) => {
        if (active !== id) return active;
        const next = nextList[Math.max(0, idx - 1)];
        return next ? next.id : null;
      });
      return nextList;
    });
  }, []);

  // Explain: Plan tabs sit beside the result tabs in the strip.
  const plans = usePlanTabs({
    conn_id,
    dialect:
      conn?.kind === "postgres"
        ? "postgres"
        : conn?.kind === "mongodb"
          ? "mongodb"
          : isMysqlKind(conn?.kind)
            ? conn.kind
            : "sqlite",
    database: target_database,
    keep_all_tabs,
    on_open: openBottomPanel,
    on_activate: setActiveId,
  });
  // Bind variables go through the same dialog Run uses; cancelling it explains
  // nothing.
  const explain_target = useCallback(
    async (analyze = false) => {
      const sources = (editorRef.current?.getTargets() ?? [])
        .map((t) => t.text.trim())
        .filter(Boolean);
      if (sources.length === 0) return;
      const bound = await resolve_bind_variables(sources);
      if (!bound) return;
      // Analyze really runs the statement, so a write is confirmed first, once
      // for the whole selection. A read only connection never asks: the
      // backend refuses the write, and asking would suggest it could go through.
      if (analyze && !is_read_only) {
        const items: ConfirmItem[] = bound
          .filter((text) => isWriteSql(text))
          .map((text) => ({
            text,
            reasons: [
              "Explain Analyze runs this statement and then rolls it back. Sequences and triggers can still have effects.",
            ],
          }));
        if (items.length > 0) {
          const ok = await ask_write_confirm({
            items,
            title: "Confirm Explain Analyze",
            confirm_label: "Run and roll back",
            description:
              items.length === 1
                ? "This statement will run for real, then be rolled back:"
                : `${items.length} statements will run for real, then be rolled back:`,
          });
          if (!ok) return;
        }
      }
      plans.explain(
        sources.map((source, i) => ({ source, statement: bound[i] })),
        analyze,
      );
    },
    [plans, resolve_bind_variables, is_read_only, ask_write_confirm],
  );
  const close_plan = plans.close;
  const close_strip_tab = useCallback(
    (id: number) => {
      if (id > 0) return close_tab(id);
      close_plan(id);
      setActiveId((active) =>
        active !== id ? active : (tabs.at(-1)?.id ?? null),
      );
    },
    [close_tab, close_plan, tabs],
  );
  const run_query = useCallback(
    async (
      id: number,
      query: string,
      range?: { from: number; to: number },
      previous?: QueryResult | null,
      agent?: AgentRunner,
    ) => {
      // Only runs Stop can reach get an id (see `canCancelRun`).
      const run_id = canCancelRun(conn?.kind) ? crypto.randomUUID() : null;
      const run_started = performance.now();
      // A run always shows its result, even if the panel was hidden.
      openBottomPanel();
      patch_tab(id, {
        running: true,
        result: null,
        started_at: run_started,
        refresh: previous ? { previous, started_at: run_started } : null,
        sql: query,
        run_id,
        stopping: false,
        stopped: false,
        winding_down: false,
      });
      // Streamed rows collect in one append only array; the tab hears about
      // them at most once per frame, as that same array plus a row count, so
      // a frame never copies the rows however many have arrived.
      const acc = createRowAccumulator((snapshot) => {
        patch_tab(id, {
          result: {
            ...snapshot,
            rows_affected: 0,
            is_select: true,
            error: null,
            elapsed_ms: 0,
          },
        });
      });
      let res: QueryResult;
      try {
        res = agent
          ? await agent(
              run_id,
              acc.push,
              target_database ?? null,
              run_schema ?? null,
            )
          : await runSqlStream(
              conn_id,
              query,
              acc.push,
              target_database,
              run_schema,
              run_id ?? undefined,
            );
      } catch (e) {
        res = {
          columns: [],
          rows: [],
          rows_affected: 0,
          is_select: false,
          error: String(e),
          elapsed_ms: 0,
        };
      }
      // Padded to the final column count, so copy, edit and export see
      // rectangular data.
      const streamed = acc.finish();
      if (res.cancelled) {
        // The user stopped it: not an error, keep what had already arrived,
        // and neither mark the range as a success nor as a failure. A stopped
        // SQL write is rolled back by the database, so no `on_modified`.
        patch_tab(id, {
          running: false,
          stopping: false,
          stopped: true,
          refresh: null,
          result: {
            ...res,
            ...streamed,
            is_select: acc.started(),
            // Measured here, from run start to the run resolving.
            elapsed_ms: Math.round(performance.now() - run_started),
          },
        });
        if (range) {
          error_ranges.current.delete(id);
          sync_errors();
          editorRef.current?.markRunResult(null);
        }
        return;
      }
      if (res.error && acc.started()) {
        // It failed after rows had already arrived: keep them, with the
        // error shown above.
        res = {
          ...res,
          ...streamed,
          is_select: true,
          elapsed_ms: Math.round(performance.now() - run_started),
        };
      }
      if (!res.is_select && !res.error) {
        on_modified?.();
        if (isSchemaDdl(query)) on_schema_modified?.();
      }
      // The resolved metadata is authoritative; pair it with accumulated rows.
      patch_tab(id, {
        running: false,
        // Stop may have been pressed just as it finished (AC-16): the real
        // result wins, so there is nothing left to stop.
        stopping: false,
        refresh: null,
        result:
          res.is_select && !res.error && acc.started()
            ? { ...res, ...streamed }
            : res,
      });
      recordRunOutcome(tab_key, query, res.error);
      if (range) {
        if (res.error)
          error_ranges.current.set(id, { ...range, message: res.error });
        else error_ranges.current.delete(id);
        sync_errors();
        editorRef.current?.markRunResult(
          range,
          res.error ? "error" : "success",
        );
      }
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps -- error_ranges is a stable ref; the React Compiler's own preserve-manual-memoization rule requires `.current` specifically here, which exhaustive-deps then (correctly, in the general case) flags as not a valid dependency — a genuine conflict between the two rules, not a missing dependency
    [
      openBottomPanel,
      patch_tab,
      conn_id,
      conn?.kind,
      target_database,
      run_schema,
      on_modified,
      on_schema_modified,
      sync_errors,
      error_ranges.current,
      tab_key,
    ],
  );

  // Comments alone hold no statement to open in the builder.
  const has_statement =
    sql_text
      .replace(/--[^\n]*/g, "")
      .replace(/\/\*[\s\S]*?\*\//g, "")
      .trim().length > 0;

  const run_all = useCallback(async () => {
    const stmts = statementRanges(sql_text)
      .map((r) => ({
        from: r.start,
        to: r.end,
        text: sql_text.slice(r.start, r.end).trim(),
      }))
      .filter((s) => s.text);
    if (stmts.length === 0) return;
    const bound_texts = await resolve_bind_variables(stmts.map((s) => s.text));
    if (!bound_texts) return;
    const bound = stmts.map((s, i) => ({ ...s, text: bound_texts[i] }));
    const ok = await confirm_if_dangerous(bound.map((s) => s.text));
    if (!ok) return;
    // Fresh batch — previous run's error markers no longer apply.
    error_ranges.current.clear();
    sync_errors();
    for (const s of bound) {
      const id = resolve_tab_id(bound.length);
      void run_query(id, s.text, { from: s.from, to: s.to });
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps -- error_ranges is a stable ref; see the identical note above run_query's own deps array
  }, [
    sql_text,
    resolve_tab_id,
    run_query,
    sync_errors,
    error_ranges.current,
    resolve_bind_variables,
    confirm_if_dangerous,
  ]);

  // Opened to run its seed (the assistant's Open in tab): run it once the
  // database picker holds the tab's database, so it runs where it was read.
  const run_on_open = useRef(!!useStudioStore.getState().runOnOpen[tab_key]);
  useEffect(() => {
    if (!run_on_open.current || (supports_multi_db && !database)) return;
    run_on_open.current = false;
    useStudioStore.getState().takeRunOnOpen(tab_key);
    void run_all();
  }, [database, supports_multi_db, run_all, tab_key]);

  // The assistant's agent tab (spec 0029 AC-12): the statement replaces the
  // text and runs read only into this tab's grid.
  const run_for_agent = useCallback(
    (request: AgentRunRequest, agent: AgentRunner) => {
      if (request.database && supports_multi_db) setDatabase(request.database);
      void run_query(
        resolve_tab_id(1),
        request.statement,
        undefined,
        undefined,
        agent,
      );
    },
    [supports_multi_db, run_query, resolve_tab_id],
  );
  useAgentTab({
    connId: conn_id,
    tabKey: tab_key,
    text: sql_text,
    setText: setSql,
    run: run_for_agent,
  });

  const run_target = useCallback(async () => {
    const targets = editorRef.current?.getTargets() ?? [];
    const stmts = targets
      .map((t) => ({ from: t.from, to: t.to, text: t.text.trim() }))
      .filter((s) => s.text);
    if (stmts.length === 0) return;
    const bound_texts = await resolve_bind_variables(stmts.map((s) => s.text));
    if (!bound_texts) return;
    const bound = stmts.map((s, i) => ({ ...s, text: bound_texts[i] }));
    const ok = await confirm_if_dangerous(bound.map((s) => s.text));
    if (!ok) return;
    error_ranges.current.clear();
    sync_errors();
    for (const s of bound) {
      const id = resolve_tab_id(bound.length);
      void run_query(id, s.text, { from: s.from, to: s.to });
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps -- error_ranges is a stable ref; see the identical note above run_query's own deps array
  }, [
    resolve_tab_id,
    run_query,
    sync_errors,
    error_ranges.current,
    resolve_bind_variables,
    confirm_if_dangerous,
  ]);

  // Drives the toolbar's Run/Stop switch.
  const plan_patch_run = plans.patch_run;
  const stop_items = useMemo(
    () => [
      ...tabs,
      ...plans.tabs.map((p) => ({
        id: p.id,
        running: p.result === null,
        run_id: p.run_id,
        stopping: p.stopping,
      })),
    ],
    [tabs, plans.tabs],
  );
  // The tab's own Stop: ends just that plan call, not every run in the editor.
  const stop_plan = useCallback(
    (plan: { id: number; run_id: string | null; stopping: boolean }) => {
      const run_id = plan.run_id;
      if (!run_id || plan.stopping) return;
      plan_patch_run(plan.id, run_id, { stopping: true });
      cancelRun(conn_id, run_id).catch((e) => {
        plan_patch_run(plan.id, run_id, { stopping: false });
        useStudioStore.getState().pushNotification({
          kind: "error",
          title: "Could not stop the plan",
          detail: String(e),
        });
      });
    },
    [conn_id, plan_patch_run],
  );
  const patch_any_run = useCallback(
    (
      id: number,
      run_id: string,
      patch: { stopping?: boolean; winding_down?: boolean },
    ) =>
      id < 0 ? plan_patch_run(id, run_id, patch) : patch_run(id, run_id, patch),
    [plan_patch_run, patch_run],
  );
  const { running_count, stop_pending, stop_all, stop_run } = useStopRuns(
    conn_id,
    stop_items,
    patch_any_run,
  );

  const active = tabs.find((t) => t.id === active_id) ?? null;
  // Rows/time for the action bar (no GridBridge for SQL results — they're
  // not paginated/editable) — null while running or on error, since there's
  // nothing meaningful to show then. Memoized so its identity is stable
  // across renders where the underlying values don't change (the effect
  // below re-registers whenever this object changes).
  const result = active?.result;
  const result_summary = useMemo(
    () =>
      active && !active.running && !active.stopped && result && !result.error
        ? {
            rows: result.is_select
              ? resultRowCount(result)
              : result.rows_affected,
            is_select: result.is_select,
            elapsed_ms: result.elapsed_ms,
          }
        : null,
    [active, result],
  );

  const {
    is_dirty,
    file_path,
    file_name,
    save: save_sql,
    open: open_sql_file,
  } = useUnsavedQueryTracking(tab_key, sql_text, setSql, pickSqlSavePath);
  const editor_scroll = useEditorScrolled();

  const set_sql_tab = useStudioStore((s) => s.setSqlTab);
  const clear_sql_tab = useStudioStore((s) => s.clearSqlTab);
  useEffect(() => {
    set_sql_tab(tab_key, {
      has_text: sql_text.trim().length > 0,
      is_dirty,
      can_run_target: sql_text.trim().length > 0,
      save: save_sql,
      run_all,
      run_target,
      has_selection,
      result: result_summary,
      file_name,
      database: database || own_database,
    });
    // Re-registers whenever the dirty flag, filename, database, or active
    // result flips; cleanup on unmount.
    return () => clear_sql_tab(tab_key);
  }, [
    tab_key,
    sql_text,
    is_dirty,
    file_name,
    save_sql,
    run_all,
    run_target,
    has_selection,
    result_summary,
    database,
    own_database,
    set_sql_tab,
    clear_sql_tab,
  ]);

  const strip_items: ResultTabSummary[] = tabs
    .map((t) => ({
      id: t.id,
      label: deriveSqlTabLabel(t.sql, target_database) ?? t.label,
      running: t.running,
      has_error: !!t.result?.error,
      stopped: t.stopped,
    }))
    .concat(
      plans.tabs.map((p) => ({
        id: p.id,
        label: p.label,
        running: p.result === null,
        has_error: !!p.result?.error,
        stopped: !!p.result?.unsupported || !!p.result?.cancelled,
        plan: true,
      })),
    );
  const active_plan = plans.tabs.find((p) => p.id === active_id) ?? null;

  const editor_pane = (
    <div className="flex h-full min-h-0 flex-col">
      {run_gate_dialogs}
      <EditorRunToolbar
        has_selection={has_selection}
        can_run_target={sql_text.trim().length > 0}
        has_text={sql_text.trim().length > 0}
        on_run_target={run_target}
        on_run_all={run_all}
        running_count={running_count}
        stop_pending={stop_pending}
        on_stop_all={stop_all}
        on_explain={
          canExplain(conn?.kind) ? () => void explain_target() : undefined
        }
        on_explain_analyze={
          canExplainAnalyze(conn?.kind)
            ? () => void explain_target(true)
            : undefined
        }
        on_open_in_builder={
          on_open_in_builder &&
          (conn?.kind === "postgres" ||
            conn?.kind === "sqlite" ||
            isMysqlKind(conn?.kind))
            ? () => {
                // Every statement in the selection, or in the whole editor
                // when nothing is selected.
                const selected = editorRef.current?.getSelectionText() ?? "";
                const text = selected.trim() ? selected : sql_text;
                on_open_in_builder(text, target_database, run_schema);
              }
            : undefined
        }
        open_in_builder_label="Open in query builder"
        can_open_in_builder={has_statement}
        db_kind={conn?.kind}
        database={supports_multi_db ? database : undefined}
        databases={supports_multi_db ? databases : undefined}
        on_database_change={supports_multi_db ? setDatabase : undefined}
        on_format={format_sql}
        on_compress={compress_sql}
        lint_enabled={lint_enabled}
        on_toggle_lint={() => setLintEnabled((v) => !v)}
        insert_labels_enabled={insert_labels_enabled}
        on_toggle_insert_labels={() => setInsertLabelsEnabled((v) => !v)}
        is_dirty={is_dirty}
        on_save={() => void save_sql()}
        on_open={() => void open_sql_file()}
        on_save_to_library={() => editorRef.current?.openSaveToLibrary()}
        on_assistant={assistant_enabled ? assistant.togglePanel : undefined}
        assistant_open={assistant.panelOpen}
      />
      {file_path && (
        <FileBreadcrumb path={file_path} scrolled={editor_scroll.scrolled} />
      )}
      <div
        className="flex min-h-0 flex-1 flex-col gap-3"
        onScrollCapture={editor_scroll.onScrollCapture}
      >
        <QueryEditor
          ref={editorRef}
          value={sql_text}
          onChange={setSql}
          onRun={() => void run_all()}
          onRunTarget={run_target}
          onExplain={
            canExplain(conn?.kind) ? () => void explain_target() : undefined
          }
          onSelectionChange={setHasSelection}
          onSave={() => void save_sql()}
          tables={effective_tables}
          schema={schema}
          schemaTables={is_pg ? schema_tables : undefined}
          sqlDialect={mysql_flavor ?? "sqlite"}
          lintEnabled={lint_enabled}
          lintReady={lint_ready}
          showInsertLabels={insert_labels_enabled}
          saveToLibrary
          assistant={editorAssistant(tab_key)}
          height="100%"
        />
      </div>
    </div>
  );

  // Zen mode (bottom panel closed): the "editor" panel always sits in this
  // same slot — only "results" mounts/unmounts — so toggling never remounts
  // the CodeMirror editor (losing cursor position/undo history). "results"
  // sizes itself from `useBottomPanelSize`'s plain remembered percentage
  // (not `react-resizable-panels`' own `defaultLayout` persistence — see
  // that hook's doc comment for why).
  return (
    <div className="flex h-full min-h-0">
      <ResizablePanelGroup
        orientation="vertical"
        className="min-h-0 min-w-0 flex-1"
        onLayoutChanged={onLayoutChanged}
        defaultLayout={defaultLayout}
      >
        <ResizablePanel
          id="top-panel"
          minSize="30%"
          className={cn("flex-col", bottomPanelOpen && "border-b")}
        >
          <div className="min-h-0 flex-1">{editor_pane}</div>
        </ResizablePanel>
        <ResizableHandle className="bg-background hover:bg-accent h-0.5!" />

        <ResizablePanel
          id="bottom-panel"
          defaultSize={bottomDefaultSize}
          minSize={10}
          collapsible
          collapsedSize={0}
          className="min-h-0 flex-col"
          panelRef={bottomPanelRef}
        >
          <div className="flex h-full min-h-0 flex-col">
            <ResultTabStrip
              items={strip_items}
              active_id={active_id}
              on_select={setActiveId}
              on_close={close_strip_tab}
              keep_all_tabs={keep_all_tabs}
              on_toggle_keep_all_tabs={() => setKeepAllTabs((v) => !v)}
              on_hide={hideBottomPanel}
            />
            <div className="min-h-0 flex-1 overflow-auto" data-selectable>
              {active_plan !== null ? (
                <PlanView
                  tab={active_plan}
                  stale={isPlanStale(active_plan.source, sql_text)}
                  on_stop={() => stop_plan(active_plan)}
                />
              ) : active === null ? (
                <div className="flex h-full flex-col items-center justify-center gap-3 px-3 py-8 text-center">
                  <Play className="text-muted-foreground size-5" />
                  <p className="text-muted-foreground text-body">
                    Run a query to see results.
                  </p>
                </div>
              ) : active.running && active.refresh ? (
                <SqlResults
                  conn_id={conn_id}
                  tab_key={`${tab_key}\u0000${active.id}`}
                  result={active.refresh.previous}
                  sql={active.sql}
                  database={target_database}
                  on_refresh={() => {}}
                  loading={{
                    started_at: active.refresh.started_at,
                    on_stop: active.run_id
                      ? () => stop_run(active.id)
                      : undefined,
                    stopping: active.stopping,
                  }}
                />
              ) : active.running &&
                active.result &&
                resultRowCount(active.result) > 0 ? (
                <div className="flex h-full min-h-0 flex-col">
                  <LoadingNote rows_loaded={resultRowCount(active.result)} />
                  <div className="min-h-0 flex-1">
                    <SqlResults
                      live
                      conn_id={conn_id}
                      tab_key={`${tab_key}\u0000${active.id}`}
                      result={active.result}
                      sql={active.sql}
                      database={target_database}
                      on_refresh={() => void run_query(active.id, active.sql)}
                    />
                  </div>
                </div>
              ) : active.running ? (
                <SqlResults
                  live
                  conn_id={conn_id}
                  tab_key={`${tab_key}\u0000${active.id}`}
                  result={PENDING_SQL_RESULT}
                  sql={active.sql}
                  database={target_database}
                  on_refresh={() => {}}
                  loading={{
                    started_at: active.started_at ?? 0,
                    on_stop: active.run_id
                      ? () => stop_run(active.id)
                      : undefined,
                    stopping: active.stopping,
                  }}
                />
              ) : active.stopped && active.result ? (
                <div className="flex h-full min-h-0 flex-col">
                  <StoppedNote
                    elapsed_ms={active.result.elapsed_ms}
                    rows_loaded={resultRowCount(active.result)}
                    winding_down={active.winding_down}
                    from_monitor={active.result.cancel_source === "monitor"}
                  />
                  {active.result.is_select && (
                    <div className="min-h-0 flex-1">
                      <SqlResults
                        conn_id={conn_id}
                        tab_key={`${tab_key}\u0000${active.id}`}
                        result={active.result}
                        sql={active.sql}
                        database={target_database}
                        on_refresh={() => void run_query(active.id, active.sql)}
                      />
                    </div>
                  )}
                </div>
              ) : active.result ? (
                <SqlResults
                  conn_id={conn_id}
                  tab_key={`${tab_key}\u0000${active.id}`}
                  result={active.result}
                  sql={active.sql}
                  database={target_database}
                  on_refresh={() =>
                    void run_query(
                      active.id,
                      active.sql,
                      undefined,
                      active.result,
                    )
                  }
                />
              ) : null}
            </div>
          </div>
        </ResizablePanel>
      </ResizablePanelGroup>
      {assistant_enabled && (
        <AssistantSlot
          tabKey={tab_key}
          connId={conn_id}
          database={target_database}
          schema={run_schema}
          getEditorContext={assistant.getEditorContext}
        />
      )}
    </div>
  );
}

/** Splits a possibly schema-qualified table reference (`singleTableSelect`'s
 *  own output shape) into the separate `table`/`schema` args `tableSchema`
 *  expects. */
function splitSchemaQualified(name: string): {
  table: string;
  schema?: string;
} {
  const dot = name.indexOf(".");
  return dot < 0
    ? { table: name }
    : { schema: name.slice(0, dot), table: name.slice(dot + 1) };
}

/** Status line above a result that is still arriving: how many rows are in
 *  so far. Stop is in the run toolbar. */
function LoadingNote({ rows_loaded }: { rows_loaded: number }) {
  return (
    <div
      role="status"
      className="text-muted-foreground bg-muted/40 text-small flex shrink-0 items-center gap-x-2 border-b px-3 py-1.5"
    >
      <Loader2 className="size-3 shrink-0 animate-spin" />
      <span>Loading, {rows_loaded.toLocaleString()} rows so far</span>
    </div>
  );
}

/** Neutral status line for a run the user stopped (never the error style):
 *  time before the stop and how many rows had already arrived, plus the
 *  "still winding down" note when the database never confirmed the cancel,
 *  plus any engine specific `note` (the Mongo console's write warning). */
function StoppedNote({
  elapsed_ms,
  rows_loaded,
  winding_down,
  note,
  from_monitor = false,
}: {
  elapsed_ms: number;
  rows_loaded: number;
  winding_down: boolean;
  note?: string;
  /** The server monitor stopped it, not this tab's Stop. */
  from_monitor?: boolean;
}) {
  return (
    <div
      role="status"
      className="text-muted-foreground bg-muted/40 text-small flex shrink-0 flex-wrap items-center gap-x-2 gap-y-0.5 border-b px-3 py-1.5"
    >
      <Square className="size-3 shrink-0" />
      <span>{stoppedStatusLine(elapsed_ms, rows_loaded)}</span>
      {from_monitor && <span>· {MONITOR_STOP_NOTE}</span>}
      {winding_down && <span>· {WINDING_DOWN_NOTE}</span>}
      {note && <span>· {note}</span>}
    </div>
  );
}

/** Stand in results for a run with nothing back yet, so the result header
 *  and its actions show under the loading overlay, same as a refresh. */
const PENDING_SQL_RESULT: QueryResult = {
  columns: [],
  rows: [],
  rows_affected: 0,
  is_select: true,
  error: null,
  elapsed_ms: 0,
};
const PENDING_MONGO_RESULT: MongoRunResult = {
  command: "",
  columns: [],
  rows: [],
  documents: [],
  rows_affected: 0,
  is_select: true,
  message: null,
  error: null,
  switch_db: null,
  elapsed_ms: 0,
};

/** Each result's editability lookup, kept per result object so switching
 *  back to a result tab reuses it instead of describing the table again.
 *  A rerun or refresh makes a new result, so it still describes fresh.
 *  `null` means the lookup ran and the result is not editable. */
const editableSourceByResult = new WeakMap<
  object,
  QueryResultEditableSource | null
>();

export function SqlResults({
  result,
  live = false,
  conn_id,
  tab_key,
  sql,
  database,
  on_refresh,
  loading,
}: {
  result: QueryResult;
  /** The run is still streaming rows in: read only, and no editability
   *  lookup per frame. It runs once for the final result. */
  live?: boolean;
  conn_id: string;
  tab_key: string;
  sql: string;
  database?: string;
  on_refresh: () => void;
  loading?: { started_at: number; on_stop?: () => void; stopping?: boolean };
}) {
  const [editable_source, setEditableSource] =
    useState<QueryResultEditableSource | null>(
      () => editableSourceByResult.get(result) ?? null,
    );
  useEffect(() => {
    // eslint-disable-next-line react-hooks/set-state-in-effect -- a new result invalidates the previous one's editability immediately; the real (async) detection follows below
    setEditableSource(editableSourceByResult.get(result) ?? null);
    if (!result.is_select || live || editableSourceByResult.has(result)) return;
    const hit = singleTableSelect(sql);
    if (!hit) return;
    const { table, schema } = splitSchemaQualified(hit.table);
    let cancelled = false;
    void tableSchema(conn_id, table, database, schema)
      .then((schema_result) => {
        const source = { table, schema: schema_result };
        editableSourceByResult.set(result, source);
        if (!cancelled) setEditableSource(source);
      })
      .catch(() => {
        // Not a real table (a view, a typo, …) — stays read-only, same as
        // any other query the detector didn't recognize.
        editableSourceByResult.set(result, null);
      });
    return () => {
      cancelled = true;
    };
  }, [result, live, sql, conn_id, database]);

  // Row count/elapsed time show in the action bar (via the sqlTabs handle's
  // `result` field) instead of here, matching where the regular table grid
  // shows the same info — the result tab strip's colored dot already covers
  // running/success/error status, so this pane only needs to show content.
  // Failed before any row: the grid shows the error in its own place.
  const failed = !!result.error && resultRowCount(result) === 0;
  if (result.is_select || failed)
    return (
      <div className="flex h-full min-h-0 flex-col overflow-hidden border">
        {result.error && !failed && (
          // Rows arrived, then the run failed: keep the rows, error on top.
          <div
            role="alert"
            className="border-destructive/30 bg-destructive/5 text-destructive text-body shrink-0 border-b px-3 py-2"
          >
            {result.error}
          </div>
        )}
        <QueryResultsGrid
          result={result}
          conn_id={conn_id}
          tab_key={tab_key}
          query_text={sql}
          editable_source={editable_source}
          database={database}
          on_refresh={on_refresh}
          loading={loading}
          on_fix={fixWithAi(tab_key)}
        />
      </div>
    );

  return (
    <div className="text-muted-foreground rounded-control text-small m-4 flex items-center gap-2 border px-3 py-1.5">
      <Badge>Done</Badge>
    </div>
  );
}

// ---- Mongo --------------------------------------------------------------

const DEFAULT_SCRIPT = ``;

interface MongoEntry {
  id: number;
  command: string;
  result: MongoRunResult | null;
  running: boolean;
  /** Same meaning as on `SqlResultTab`: the run's id (only when Stop can
   *  reach it), the pending Stop, and how a stopped run ended. */
  run_id: string | null;
  stopping: boolean;
  stopped: boolean;
  winding_down: boolean;
  started_at?: number;
  refresh?: { previous: MongoRunResult; started_at: number } | null;
}

/** Strip `//` comment lines — the console's commands are the real payload. */
function strip_comments(s: string): string {
  return s
    .split("\n")
    .map((l) => (l.trim().startsWith("//") ? "" : l))
    .join("\n")
    .trim();
}

/** A singleton MongoDB console per connection. Accepts JSON find/aggregate
 *  queries and a small shell subset (`use`, `show dbs`, `show collections`,
 *  `db.<coll>.find/count/countDocuments/distinct/aggregate`). No JS is
 *  evaluated — commands are parsed and executed directly. The editor is a
 *  JavaScript-flavoured CodeMirror instance (shared with the SQL editor) so
 *  commands get syntax colors, and run-all / run-selection behave like SQL. */
function MongoEditorBody({
  conn_id,
  tab_key,
  database,
  on_modified,
  on_open_in_builder,
}: {
  conn_id: string;
  tab_key: string;
  database: string;
  /** Called after a successful write (insertOne/updateMany/deleteOne/…) so
   *  an already-open grid tab on the same collection refreshes instead of
   *  showing stale data until a manual reload. */
  on_modified?: () => void;
  on_open_in_builder?: (text: string, database: string) => void;
}) {
  // The connection's own database vs. the CURRENT one (switched via the
  // toolbar picker below, or by typing `use <db>` — both update `db`,
  // console has always supported the latter, the picker is just a more
  // discoverable way to do the same thing).
  const [db, setDb] = useState(database);
  const [databases, setDatabases] = useState<string[]>([]);
  useEffect(() => {
    let cancelled = false;
    void catalogOverview(conn_id)
      .then((overview) => {
        if (!cancelled) setDatabases(overview.databases);
      })
      .catch(() => {
        /* picker stays empty — `use <db>` still works as free text */
      });
    return () => {
      cancelled = true;
    };
  }, [conn_id]);
  // Collection names, offered as `db.<TAB>` completions — bare JSON queries
  // (no `db.<collection>.` prefix) aren't supported; every command names its
  // collection explicitly, same as the real Mongo shell. Refetched on every
  // `db` change (including a typed `use <db>`, not just the picker) — this
  // used to only ever fetch the connection's OWN database once on mount,
  // silently offering the wrong database's collection names after a switch.
  const [collections, setCollections] = useState<string[]>([]);
  const [collections_db, setCollectionsDb] = useState<string | null>(null);

  const {
    panelRef: bottomPanelRef,
    defaultLayout,
    onLayoutChanged,
    defaultSize: bottomDefaultSize,
    bottomPanelOpen,
    openBottomPanel,
    closeBottomPanel: hideBottomPanel,
  } = useBottomPanelSize({
    conn_id,
    tab_key,
    panelIds: ["top-panel", "bottom-panel"],
    storage: localStorage,
  });

  // Seed text handed over by other features (e.g. opening a picked .js file):
  // openMongoConsole(connId, database, text) stashes it under this tab's key;
  // read it once here. The store entry itself is removed when the tab closes
  // (same one-shot mechanism openSql uses for the SQL side).
  const [script, setScriptRaw] = useState(
    () => useStudioStore.getState().sqlSeeds[tab_key] ?? DEFAULT_SCRIPT,
  );
  const editorRef = useRef<QueryEditorHandle>(null);
  const assistant = useAssistantBridge(tab_key, editorRef);
  const { ranges: error_ranges, sync: sync_errors } = useErrorRanges(editorRef);
  // Drives the action bar's run-target button wording ("Run selection" vs.
  // "Run query" at the cursor) — see QueryEditorProps.onSelectionChange.
  const [has_selection, setHasSelection] = useState(false);
  // Toolbar toggle for the live shell-syntax linter — see the identical
  // state in SqlEditorBody above.
  const [lint_enabled, setLintEnabled] = useState(true);
  const setScript = useCallback(
    (v: string) => {
      const text = v ?? DEFAULT_SCRIPT;
      setScriptRaw(text);
      // Keeps sqlSeeds live (not just the one-shot initial value) so
      // workspace-persistence.ts can snapshot "what the user was typing".
      useStudioStore.getState().updateSqlSeed(tab_key, text);
      // Stale error markers stop meaning anything once the text they were
      // pointing at has changed.
      if (error_ranges.current.size > 0) {
        error_ranges.current.clear();
        sync_errors();
      }
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps -- error_ranges is a stable ref; see the identical note above run_query's own deps array
    [sync_errors, tab_key, error_ranges.current],
  );
  // Belt-and-suspenders: every consumer below reads THIS, never the raw
  // state directly — closes off any path (even one the setter guard above
  // doesn't cover, e.g. dev-mode HMR preserving a stale/mismatched state
  // shape across an edit to this file) that could hand a non-string to
  // `.trim()`/`.slice()`/CodeMirror's `value` prop.
  const script_text =
    typeof script === "string" ? script : String(script ?? "");
  // Dynamically imported (not a static import up top) so prettier's
  // standalone bundle + babel/estree plugins — sizeable, and this is the
  // only place in the app that would ever need them — only ever load once
  // the user actually clicks Format, not on every editor mount.
  const format_script = useCallback(async () => {
    try {
      const [{ format }, babel, estree] = await Promise.all([
        import("prettier/standalone"),
        import("prettier/plugins/babel"),
        import("prettier/plugins/estree"),
      ]);
      const formatted = await format(script_text, {
        parser: "babel",
        plugins: [babel.default, estree.default],
      });
      setScript(formatted);
    } catch {
      // Leave the text untouched — e.g. a `use <db>` shell command isn't
      // valid JS, so a script mixing it in fails to parse; same fallback
      // as the SQL editor's format_sql.
    }
  }, [script_text, setScript]);
  const [entries, setEntries] = useState<MongoEntry[]>([]);
  const [active_id, setActiveId] = useState<number | null>(null);
  const next_id = useRef(0);
  // Explain: Plan tabs sit beside the result tabs in the strip. The console
  // holds one command at a time, so there are no bind variables to ask for,
  // and Explain only reads, so nothing needs confirming.
  const [keep_all_tabs, setKeepAllTabs] = useState(false);
  const plans = usePlanTabs({
    conn_id,
    dialect: "mongodb",
    console_database: db,
    keep_all_tabs,
    on_open: openBottomPanel,
    on_activate: setActiveId,
  });

  useEffect(() => {
    let cancelled = false;
    void (async () => {
      try {
        const objects = await listSchemaObjects(
          conn_id,
          "",
          "table",
          db && db !== database ? db : undefined,
        );
        if (cancelled) return;
        setCollections(objects.map((o) => o.name));
        setCollectionsDb(db);
      } catch {
        /* sidebar already reports connection errors */
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [conn_id, db, database]);

  const patch = useCallback((id: number, p: Partial<MongoEntry>) => {
    setEntries((cur) => cur.map((e) => (e.id === id ? { ...e, ...p } : e)));
  }, []);
  // Only while the entry still belongs to `run_id` (see `useStopRuns`).
  const patch_run = useCallback(
    (id: number, run_id: string, p: Partial<MongoEntry>) => {
      setEntries((cur) =>
        cur.map((e) =>
          e.id === id && e.run_id === run_id ? { ...e, ...p } : e,
        ),
      );
    },
    [],
  );
  const conn_kind = useStudioStore(
    (s) => s.open.find((c) => c.id === conn_id)?.kind,
  );
  // Same gate as the SQL tab's (spec 0007): a Production connection, or one
  // with Confirm before writes on, asks before a command that writes. A read
  // only connection has no env reason, so it never asks and the backend's
  // refusal is the answer.
  const {
    ask: ask_write_confirm,
    env_reason,
    dialog: write_confirm_dialog,
  } = useWriteConfirm(conn_id);
  const confirm_writes = useCallback(
    (texts: string[]): Promise<boolean> => {
      if (!env_reason) return Promise.resolve(true);
      const items: ConfirmItem[] = texts
        .filter(isWriteMongo)
        .map((text) => ({ text, reasons: [env_reason] }));
      if (items.length === 0) return Promise.resolve(true);
      return ask_write_confirm({
        items,
        description:
          items.length === 1
            ? "This command needs confirmation before it runs:"
            : `${items.length} commands in this run need confirmation before they run:`,
      });
    },
    [env_reason, ask_write_confirm],
  );

  const run_query = useCallback(
    async (
      id: number,
      text: string,
      range?: { from: number; to: number },
      previous?: MongoRunResult | null,
      agent?: AgentRunner,
    ) => {
      // A run always shows its result, even if the panel was hidden.
      openBottomPanel();
      // Only runs Stop can reach get an id (see `canCancelRun`).
      const run_id = canCancelRun(conn_kind) ? crypto.randomUUID() : null;
      const run_started = performance.now();
      patch(id, {
        running: true,
        result: null,
        started_at: run_started,
        refresh: previous ? { previous, started_at: run_started } : null,
        run_id,
        stopping: false,
        stopped: false,
        winding_down: false,
      });
      const flag_error = (message: string) => {
        if (!range) return;
        error_ranges.current.set(id, { ...range, message });
        sync_errors();
      };
      // Rows and their documents collect in one append only pair of arrays;
      // the tab hears about them at most once per frame.
      const acc = createRowAccumulator((snapshot) => {
        patch(id, {
          result: {
            command: text,
            ...snapshot,
            documents: snapshot.documents ?? [],
            rows_affected: 0,
            is_select: true,
            message: null,
            error: null,
            switch_db: null,
            elapsed_ms: 0,
          },
        });
      });
      try {
        let res: MongoRunResult = agent
          ? await agent(run_id, acc.push, db, null).then((r) => ({
              command: text,
              columns: r.columns,
              rows: r.rows,
              documents: [],
              rows_affected: 0,
              is_select: true,
              message: null,
              error: r.error ?? null,
              switch_db: null,
              elapsed_ms: r.elapsed_ms,
              cancelled: r.cancelled,
            }))
          : await runMongoStream(
              conn_id,
              db,
              null,
              text,
              acc.push,
              run_id ?? undefined,
            );
        // Rows that streamed in are not in the result: put them back.
        const streamed = acc.finish();
        if (acc.started()) {
          res = {
            ...res,
            ...streamed,
            documents: streamed.documents ?? [],
            is_select: true,
          };
        }
        if (res.cancelled) {
          // The user stopped it: not an error and no success mark. MongoDB
          // has no rollback, so a stopped write may have changed documents:
          // refresh open grids for it. Rows already received stay.
          patch(id, {
            stopped: true,
            result: {
              ...res,
              // Measured here, from run start to the run resolving.
              elapsed_ms: Math.round(performance.now() - run_started),
            },
          });
          if (range) {
            error_ranges.current.delete(id);
            sync_errors();
            editorRef.current?.markRunResult(null);
          }
          if (looksLikeMongoWrite(text)) on_modified?.();
          return;
        }
        patch(id, { result: res });
        recordRunOutcome(tab_key, text, res.error);
        if (res.switch_db) setDb(res.switch_db);
        if (res.error) {
          flag_error(res.error);
          if (range) editorRef.current?.markRunResult(range, "error");
        } else {
          if (range) {
            error_ranges.current.delete(id);
            sync_errors();
            editorRef.current?.markRunResult(range);
          }
          if (!res.is_select) on_modified?.();
        }
      } catch (e) {
        const message = String(e);
        // A failure after rows had already arrived keeps them, with the
        // error shown above; before the first row it is the error alone.
        const streamed = acc.finish();
        patch(id, {
          result: acc.started()
            ? {
                command: text,
                ...streamed,
                documents: streamed.documents ?? [],
                rows_affected: 0,
                is_select: true,
                message: null,
                error: message,
                switch_db: null,
                elapsed_ms: Math.round(performance.now() - run_started),
              }
            : {
                command: text,
                columns: [],
                rows: [],
                documents: [],
                rows_affected: 0,
                is_select: false,
                message: null,
                error: message,
                switch_db: null,
                elapsed_ms: 0,
              },
        });
        recordRunOutcome(tab_key, text, message);
        flag_error(message);
        if (range) editorRef.current?.markRunResult(range, "error");
      } finally {
        patch(id, { running: false, stopping: false, refresh: null });
      }
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps -- error_ranges is a stable ref; see the identical note above SqlEditorBody's run_query
    [
      openBottomPanel,
      patch,
      conn_id,
      conn_kind,
      db,
      sync_errors,
      on_modified,
      error_ranges.current,
    ],
  );

  // "New tab per run" (the result strip's leading toggle) — same semantics
  // as the SQL console's: OFF (default) reuses ONE tab across repeat
  // single-statement runs instead of piling up a new one every time, ON
  // always opens a fresh result tab; a run that actually produces more than one
  // statement still gets one tab each.
  const reusable_entry_id = useRef<number | null>(null);
  const run_in_tab = useCallback(
    (
      text: string,
      range: { from: number; to: number } | undefined,
      batch_len: number,
      agent?: AgentRunner,
    ) => {
      if (!keep_all_tabs && batch_len === 1) {
        // Nothing marked reusable yet (toggled off just now, or this is the
        // very first run) — reuse whatever tab is already active instead of
        // opening one throwaway tab first, so turning the toggle off takes
        // effect on the very next run, not the one after.
        const reuse_id = reusable_entry_id.current ?? active_id;
        if (reuse_id !== null) {
          reusable_entry_id.current = reuse_id;
          setActiveId(reuse_id);
          void run_query(reuse_id, text, range, undefined, agent);
          return;
        }
      }
      const id = ++next_id.current;
      setEntries((cur) => [
        ...cur,
        {
          id,
          command: text,
          result: null,
          running: true,
          run_id: null,
          stopping: false,
          stopped: false,
          winding_down: false,
          started_at: performance.now(),
        },
      ]);
      setActiveId(id);
      if (!keep_all_tabs && batch_len === 1) reusable_entry_id.current = id;
      void run_query(id, text, range, undefined, agent);
    },
    [keep_all_tabs, run_query, active_id],
  );

  const run_all = useCallback(async () => {
    const stmts = statementRanges(script_text)
      .map((r) => ({
        from: r.start,
        to: r.end,
        text: strip_comments(script_text.slice(r.start, r.end)),
      }))
      .filter((s) => s.text);
    if (stmts.length === 0) return;
    if (!(await confirm_writes(stmts.map((s) => s.text)))) return;
    // Fresh batch — previous run's error markers no longer apply.
    error_ranges.current.clear();
    sync_errors();
    for (const s of stmts) {
      run_in_tab(s.text, { from: s.from, to: s.to }, stmts.length);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps -- error_ranges is a stable ref; see the identical note above SqlEditorBody's run_query
  }, [
    script_text,
    run_in_tab,
    sync_errors,
    error_ranges.current,
    confirm_writes,
  ]);

  // Opened to run its seed (the assistant's Open in tab).
  const run_on_open = useRef(!!useStudioStore.getState().runOnOpen[tab_key]);
  useEffect(() => {
    if (!run_on_open.current) return;
    run_on_open.current = false;
    useStudioStore.getState().takeRunOnOpen(tab_key);
    void run_all();
  }, [run_all, tab_key]);

  // The assistant's agent tab (spec 0029 AC-12), as in the SQL tab.
  const run_for_agent = useCallback(
    (request: AgentRunRequest, agent: AgentRunner) => {
      if (request.database) setDb(request.database);
      run_in_tab(request.statement, undefined, 1, agent);
    },
    [run_in_tab],
  );
  useAgentTab({
    connId: conn_id,
    tabKey: tab_key,
    text: script_text,
    setText: setScript,
    run: run_for_agent,
  });

  const run_target = useCallback(async () => {
    const targets = editorRef.current?.getTargets() ?? [];
    const stmts = targets
      .map((t) => ({ from: t.from, to: t.to, text: strip_comments(t.text) }))
      .filter((s) => s.text);
    if (stmts.length === 0) return;
    if (!(await confirm_writes(stmts.map((s) => s.text)))) return;
    error_ranges.current.clear();
    sync_errors();
    for (const s of stmts) {
      run_in_tab(s.text, { from: s.from, to: s.to }, stmts.length);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps -- error_ranges is a stable ref; see the identical note above SqlEditorBody's run_query
  }, [run_in_tab, sync_errors, error_ranges.current, confirm_writes]);

  const close_tab = useCallback((id: number) => {
    if (reusable_entry_id.current === id) reusable_entry_id.current = null;
    setEntries((cur) => {
      const idx = cur.findIndex((e) => e.id === id);
      const nextList = cur.filter((e) => e.id !== id);
      setActiveId((active) => {
        if (active !== id) return active;
        const next = nextList[Math.max(0, idx - 1)];
        return next ? next.id : null;
      });
      return nextList;
    });
  }, []);

  const explain_target = useCallback(
    (analyze = false) => {
      const sources = (editorRef.current?.getTargets() ?? [])
        .map((t) => strip_comments(t.text))
        .filter(Boolean);
      plans.explain(
        sources.map((source) => ({ source, statement: source })),
        analyze,
      );
    },
    [plans],
  );
  const close_plan = plans.close;
  const close_strip_tab = useCallback(
    (id: number) => {
      if (id > 0) return close_tab(id);
      close_plan(id);
      setActiveId((active) =>
        active !== id ? active : (entries.at(-1)?.id ?? null),
      );
    },
    [close_tab, close_plan, entries],
  );
  const plan_patch_run = plans.patch_run;
  const stop_plan = useCallback(
    (plan: { id: number; run_id: string | null; stopping: boolean }) => {
      const run_id = plan.run_id;
      if (!run_id || plan.stopping) return;
      plan_patch_run(plan.id, run_id, { stopping: true });
      cancelRun(conn_id, run_id).catch((e) => {
        plan_patch_run(plan.id, run_id, { stopping: false });
        useStudioStore.getState().pushNotification({
          kind: "error",
          title: "Could not stop the plan",
          detail: String(e),
        });
      });
    },
    [conn_id, plan_patch_run],
  );

  const active = entries.find((e) => e.id === active_id) ?? null;

  const pick_path = useCallback(async () => {
    const path = await saveDialog({
      defaultPath: "console.js",
      filters: [{ name: "JavaScript console", extensions: ["js"] }],
    });
    return !path || Array.isArray(path) ? null : path;
  }, []);
  const {
    is_dirty,
    file_path,
    file_name,
    save: save_script,
    open: open_script_file,
  } = useUnsavedQueryTracking(tab_key, script_text, setScript, pick_path);
  const editor_scroll = useEditorScrolled();

  const set_sql_tab = useStudioStore((s) => s.setSqlTab);
  const clear_sql_tab = useStudioStore((s) => s.clearSqlTab);
  useEffect(() => {
    set_sql_tab(tab_key, {
      has_text: script_text.trim().length > 0,
      is_dirty,
      can_run_target: script_text.trim().length > 0,
      save: save_script,
      run_all,
      run_target,
      has_selection,
      file_name,
      database: db,
    });
    return () => clear_sql_tab(tab_key);
  }, [
    tab_key,
    script_text,
    is_dirty,
    file_name,
    db,
    save_script,
    run_all,
    run_target,
    has_selection,
    set_sql_tab,
    clear_sql_tab,
  ]);

  const strip_items: ResultTabSummary[] = entries
    .map((e) => ({
      id: e.id,
      label:
        deriveMongoTabLabel(e.command, db) ??
        e.command.split("\n")[0].slice(0, 40),
      running: e.running,
      has_error: !!e.result?.error,
      stopped: e.stopped,
    }))
    .concat(
      plans.tabs.map((p) => ({
        id: p.id,
        label: p.label,
        running: p.result === null,
        has_error: !!p.result?.error,
        stopped: !!p.result?.unsupported || !!p.result?.cancelled,
        plan: true,
      })),
    );
  const active_plan = plans.tabs.find((p) => p.id === active_id) ?? null;

  const stop_items = useMemo(
    () => [
      ...entries,
      ...plans.tabs.map((p) => ({
        id: p.id,
        running: p.result === null,
        run_id: p.run_id,
        stopping: p.stopping,
      })),
    ],
    [entries, plans.tabs],
  );
  const patch_any_run = useCallback(
    (
      id: number,
      run_id: string,
      patch: { stopping?: boolean; winding_down?: boolean },
    ) =>
      id < 0 ? plan_patch_run(id, run_id, patch) : patch_run(id, run_id, patch),
    [plan_patch_run, patch_run],
  );
  const { running_count, stop_pending, stop_all, stop_run } = useStopRuns(
    conn_id,
    stop_items,
    patch_any_run,
  );

  const editor_pane = (
    <div className="flex h-full min-h-0 flex-col">
      {write_confirm_dialog}
      <EditorRunToolbar
        has_selection={has_selection}
        can_run_target={script_text.trim().length > 0}
        has_text={script_text.trim().length > 0}
        on_run_target={run_target}
        on_run_all={run_all}
        running_count={running_count}
        stop_pending={stop_pending}
        on_stop_all={stop_all}
        on_explain={() => explain_target()}
        on_explain_analyze={() => explain_target(true)}
        on_open_in_builder={
          on_open_in_builder &&
          (() => {
            // The statement Run would run: the selection, or the one at the
            // cursor.
            const target = editorRef.current?.getTargets()[0];
            const text = target && strip_comments(target.text);
            if (text) on_open_in_builder(text, db);
          })
        }
        db_kind="mongodb"
        database={db}
        databases={databases}
        on_database_change={setDb}
        on_format={() => void format_script()}
        lint_enabled={lint_enabled}
        on_toggle_lint={() => setLintEnabled((v) => !v)}
        is_dirty={is_dirty}
        on_save={() => void save_script()}
        on_open={() => void open_script_file()}
        on_save_to_library={() => editorRef.current?.openSaveToLibrary()}
        on_assistant={assistantAvailable() ? assistant.togglePanel : undefined}
        assistant_open={assistant.panelOpen}
      />
      {file_path && (
        <FileBreadcrumb path={file_path} scrolled={editor_scroll.scrolled} />
      )}
      <div
        className="flex min-h-0 flex-1 flex-col gap-3"
        onScrollCapture={editor_scroll.onScrollCapture}
      >
        <QueryEditor
          ref={editorRef}
          value={script_text}
          onChange={setScript}
          onRun={() => void run_all()}
          onRunTarget={run_target}
          onExplain={() => explain_target()}
          onSelectionChange={setHasSelection}
          onSave={() => void save_script()}
          language="js"
          jsCompletions={collections}
          connId={conn_id}
          lintEnabled={lint_enabled}
          lintReady={collections_db === db}
          saveToLibrary
          assistant={editorAssistant(tab_key)}
          height="100%"
        />
      </div>
    </div>
  );

  // Zen mode (bottom panel closed): "top-pannel" always sits in this same slot —
  // only "results" mounts/unmounts — see the identical `SqlEditorBody` block
  // above for why.
  return (
    <div className="flex h-full min-h-0">
      <ResizablePanelGroup
        orientation="vertical"
        className="min-h-0 min-w-0 flex-1"
        onLayoutChanged={onLayoutChanged}
        defaultLayout={defaultLayout}
      >
        <ResizablePanel
          id="top-panel"
          minSize="30%"
          className={cn("flex-col", bottomPanelOpen && "border-b")}
        >
          <div className="min-h-0 flex-1">{editor_pane}</div>
          {/* {zen && <BottomPanelDragHandle />} */}
        </ResizablePanel>

        <ResizableHandle className="bg-background hover:bg-accent h-0.5!" />

        <ResizablePanel
          id="bottom-panel"
          defaultSize={bottomDefaultSize}
          minSize={10}
          collapsible
          collapsedSize={0}
          className="min-h-0 flex-col"
          panelRef={bottomPanelRef}
        >
          <div className="flex h-full min-h-0 flex-col">
            <ResultTabStrip
              items={strip_items}
              active_id={active_id}
              on_select={setActiveId}
              on_close={close_strip_tab}
              keep_all_tabs={keep_all_tabs}
              on_toggle_keep_all_tabs={() => setKeepAllTabs((v) => !v)}
              on_hide={hideBottomPanel}
            />
            <div className="min-h-0 flex-1 overflow-auto" data-selectable>
              {active_plan !== null ? (
                <PlanView
                  tab={active_plan}
                  stale={isPlanStale(active_plan.source, script_text)}
                  on_stop={() => stop_plan(active_plan)}
                />
              ) : !active ? (
                <div className="flex h-full flex-col items-center justify-center gap-3 px-3 py-8 text-center">
                  <Play className="text-muted-foreground size-5" />
                  <p className="text-muted-foreground text-body">
                    Run a command to see results.
                  </p>
                </div>
              ) : active.running && active.refresh ? (
                <MongoResults
                  entry={{ ...active, result: active.refresh.previous }}
                  conn_id={conn_id}
                  tab_key={`${tab_key}\u0000${active.id}`}
                  database={db}
                  on_refresh={() => {}}
                  loading={{
                    started_at: active.refresh.started_at,
                    on_stop: active.run_id
                      ? () => stop_run(active.id)
                      : undefined,
                    stopping: active.stopping,
                  }}
                />
              ) : active.running &&
                active.result &&
                resultRowCount(active.result) > 0 ? (
                <div className="flex h-full min-h-0 flex-col">
                  <LoadingNote rows_loaded={resultRowCount(active.result)} />
                  <div className="min-h-0 flex-1">
                    <MongoResults
                      live
                      entry={active}
                      conn_id={conn_id}
                      tab_key={`${tab_key}\u0000${active.id}`}
                      database={db}
                      on_refresh={() =>
                        void run_query(active.id, active.command)
                      }
                    />
                  </div>
                </div>
              ) : active.running ? (
                <MongoResults
                  live
                  entry={{ ...active, result: PENDING_MONGO_RESULT }}
                  conn_id={conn_id}
                  tab_key={`${tab_key}\u0000${active.id}`}
                  database={db}
                  on_refresh={() => {}}
                  loading={{
                    started_at: active.started_at ?? 0,
                    on_stop: active.run_id
                      ? () => stop_run(active.id)
                      : undefined,
                    stopping: active.stopping,
                  }}
                />
              ) : active.stopped && active.result ? (
                <div className="flex h-full min-h-0 flex-col">
                  <StoppedNote
                    elapsed_ms={active.result.elapsed_ms}
                    rows_loaded={resultRowCount(active.result)}
                    winding_down={active.winding_down}
                    note={MONGO_WRITE_NOTE}
                    from_monitor={active.result.cancel_source === "monitor"}
                  />
                  {resultRowCount(active.result) > 0 && (
                    <div className="min-h-0 flex-1">
                      <MongoResults
                        entry={active}
                        conn_id={conn_id}
                        tab_key={`${tab_key}\u0000${active.id}`}
                        database={db}
                        on_refresh={() =>
                          void run_query(active.id, active.command)
                        }
                      />
                    </div>
                  )}
                </div>
              ) : active.result ? (
                <MongoResults
                  entry={active}
                  conn_id={conn_id}
                  tab_key={`${tab_key}\u0000${active.id}`}
                  database={db}
                  on_refresh={() =>
                    void run_query(
                      active.id,
                      active.command,
                      undefined,
                      active.result,
                    )
                  }
                />
              ) : null}
            </div>
          </div>
        </ResizablePanel>
      </ResizablePanelGroup>
      <AssistantSlot
        tabKey={tab_key}
        connId={conn_id}
        database={db}
        getEditorContext={assistant.getEditorContext}
      />
    </div>
  );
}

function MongoResults({
  entry,
  live = false,
  conn_id,
  tab_key,
  database,
  on_refresh,
  loading,
}: {
  entry: MongoEntry;
  /** The run is still streaming rows in: no editability lookup per frame. */
  live?: boolean;
  conn_id: string;
  tab_key: string;
  database: string;
  on_refresh: () => void;
  loading?: { started_at: number; on_stop?: () => void; stopping?: boolean };
}) {
  const result = entry.result!;
  const [editable_source, setEditableSource] =
    useState<QueryResultEditableSource | null>(
      () => editableSourceByResult.get(result) ?? null,
    );
  useEffect(() => {
    // eslint-disable-next-line react-hooks/set-state-in-effect -- a new result invalidates the previous one's editability immediately; the real (async) detection follows below
    setEditableSource(editableSourceByResult.get(result) ?? null);
    if (
      result.error ||
      !result.is_select ||
      live ||
      editableSourceByResult.has(result)
    )
      return;
    const hit = singleCollectionQuery(entry.command);
    if (!hit) return;
    let cancelled = false;
    void tableSchema(conn_id, hit.table, database)
      .then((schema) => {
        const source = { table: hit.table, schema };
        editableSourceByResult.set(result, source);
        if (!cancelled) setEditableSource(source);
      })
      .catch(() => {
        // Not a real collection (a typo, a view-like aggregation output, …)
        // — stays read-only, same as any other command the detector missed.
        editableSourceByResult.set(result, null);
      });
    return () => {
      cancelled = true;
    };
  }, [entry.command, result, live, conn_id, database]);

  const has_rows = result.is_select && resultRowCount(result) > 0;
  const query_result: QueryResult = {
    columns: result.columns,
    rows: result.rows,
    row_count: result.row_count,
    rows_affected: result.rows_affected,
    is_select: result.is_select,
    error: result.error,
    elapsed_ms: result.elapsed_ms,
  };
  return (
    <div className="flex h-full min-h-0 flex-col gap-2">
      {result.error && has_rows && (
        // Rows arrived, then the run failed: keep the rows, error on top.
        <div
          role="alert"
          className="border-destructive/30 bg-destructive/5 text-destructive text-body shrink-0 border-b px-3 py-2 whitespace-pre-wrap"
        >
          {result.error}
        </div>
      )}
      <QueryResultsGrid
        result={query_result}
        conn_id={conn_id}
        tab_key={tab_key}
        query_text={entry.command}
        query_language="js"
        message={result.message ?? undefined}
        editable_source={editable_source}
        database={database}
        on_refresh={on_refresh}
        loading={loading}
        on_fix={fixWithAi(tab_key)}
      />
    </div>
  );
}

// ---- Public entry point --------------------------------------------------

export type EditorTabProps =
  | {
      kind: "sql";
      conn_id: string;
      tab_key: string;
      tables?: string[];
      on_modified?: () => void;
      /** Called specifically when a run statement was schema-changing DDL —
       *  wire to a broader refresh than `on_modified` (open table tabs'
       *  data AND schema, not just the sidebar's table list). */
      on_schema_modified?: () => void;
      /** Opens the selection, or the whole text, in the query builder.
       *  Omitted = no Open in builder button. */
      on_open_in_builder?: (
        text: string,
        database: string | undefined,
        schema: string | undefined,
      ) => void;
    }
  | {
      kind: "mongo-console";
      conn_id: string;
      tab_key: string;
      database: string;
      /** Called after a successful write (insertOne/updateMany/deleteOne/…)
       *  so an already-open grid tab on the same collection refreshes. */
      on_modified?: () => void;
      /** Opens the aggregate at the cursor in the aggregation builder.
       *  Omitted = no Open in builder button. */
      on_open_in_builder?: (text: string, database: string) => void;
    };

/** The SQL console and the Mongo shell console are the same shape end to
 *  end — one query editor, a strip of independent result tabs (one per run
 *  statement), unsaved-text tracking wired into the action bar's Save
 *  button — differing only in how a query actually runs and what a result
 *  looks like. Kept in one file (dispatching on `kind`) so that shape stays
 *  obviously in sync instead of drifting between two copies. */
export function EditorTab(props: EditorTabProps) {
  if (props.kind === "sql") {
    return (
      <SqlEditorBody
        conn_id={props.conn_id}
        tab_key={props.tab_key}
        tables={props.tables}
        on_modified={props.on_modified}
        on_schema_modified={props.on_schema_modified}
        on_open_in_builder={props.on_open_in_builder}
      />
    );
  }
  return (
    <MongoEditorBody
      conn_id={props.conn_id}
      tab_key={props.tab_key}
      database={props.database}
      on_modified={props.on_modified}
      on_open_in_builder={props.on_open_in_builder}
    />
  );
}
