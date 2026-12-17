import type { ConnectionInfo, TableRef } from "../api/types";
import { loadWorkspaceState, saveWorkspaceState } from "../api/workspace-state";
import { tabKey, type StudioTab } from "./tab-utils";
import { DEFAULT_WORKSPACE } from "./workspace";
import type { PaneNode } from "./pane-layout";
import {
  upgradeQueryBuilderSetup,
  type AggregationSetup,
  type QueryBuilderSetup,
  type CompareSetup,
  type SavedWorkspace,
  type StudioStore,
} from "./types";

/** Identity a connection's saved workspace is filed under — NEVER the
 *  runtime `conn_id` (a fresh UUID every connect). It is the `conn_key`
 *  Rust worked out at connect (spec 0032): `saved:<id>` for a saved entry,
 *  else the full target. `null` means "file nothing" (a database with no
 *  file yet). TypeScript never builds a key from connection fields. */
export function stableConnKey(
  conn: Pick<ConnectionInfo, "conn_key">,
): string | null {
  return conn.conn_key ?? null;
}

/** The key a connection's state is filed under right now, or null to file
 *  nothing: its `conn_key`, unless that names a saved entry that no longer
 *  exists (deleted while its session stayed open, spec 0032 AC-12). Only
 *  checked once saved entries have loaded. */
export function fileKeyOf(
  state: Pick<StudioStore, "savedLocal" | "savedLocalLoaded">,
  conn: Pick<ConnectionInfo, "conn_key">,
): string | null {
  const key = stableConnKey(conn);
  if (!key || !key.startsWith("saved:") || !state.savedLocalLoaded) return key;
  const id = key.slice("saved:".length);
  return Object.values(state.savedLocal).some((p) => p.id === id) ? key : null;
}

/** Which pending entry a connection takes over (spec 0032 AC-6, AC-8): the
 *  one under its own `conn_key`, else the first of its `claim_keys` that has
 *  one. `null` with nothing to claim. */
export function claimKeyOf(
  pending: Record<string, SavedWorkspace>,
  conn: Pick<ConnectionInfo, "conn_key" | "claim_keys">,
): string | null {
  if (!conn.conn_key) return null;
  for (const k of [conn.conn_key, ...(conn.claim_keys ?? [])])
    if (pending[k]) return k;
  return null;
}

/** `saved` with every compare side that pointed at one of `from` pointed at
 *  `to` instead, so a claimed workspace's compare tabs still find their own
 *  connection under its new key. */
export function rekeyCompareRefs(
  saved: SavedWorkspace,
  from: readonly string[],
  to: string,
): SavedWorkspace {
  if (!saved.compareSetups) return saved;
  const fix = (ref: TableRef | null): TableRef | null =>
    ref && from.includes(ref.conn_key) ? { ...ref, conn_key: to } : ref;
  return {
    ...saved,
    compareSetups: Object.fromEntries(
      Object.entries(saved.compareSetups).map(([k, v]) => [
        k,
        { ...v, left: fix(v.left), right: fix(v.right) },
      ]),
    ),
  };
}

/** State with everything filed under `key` dropped (spec 0032 AC-12): its
 *  pending workspace, and the diagram layouts of any open session of it.
 *  The open session's tabs stay until it is closed. */
export function clearStateFor(
  state: StudioStore,
  key: string,
): Pick<StudioStore, "pendingWorkspaceRestore" | "relationLayouts"> {
  let { pendingWorkspaceRestore, relationLayouts } = state;
  if (pendingWorkspaceRestore[key]) {
    pendingWorkspaceRestore = { ...pendingWorkspaceRestore };
    delete pendingWorkspaceRestore[key];
  }
  for (const conn of state.open) {
    if (stableConnKey(conn) !== key || !relationLayouts[conn.id]) continue;
    relationLayouts = { ...relationLayouts };
    delete relationLayouts[conn.id];
  }
  return { pendingWorkspaceRestore, relationLayouts };
}

/** Give SQL tabs saved before their key carried a connection (`sql:0`) the
 *  connection they're being restored into, so they stop sharing store
 *  entries with another connection's same-numbered tab. Rewrites every place
 *  the old key was stored: the tab list, the active tab, the pane layout and
 *  the saved editor text. Returns `saved` itself when nothing needs it. */
export function stampLegacySqlTabs(
  saved: SavedWorkspace,
  connId: string,
): SavedWorkspace {
  const renamed = new Map<string, string>();
  const tabs = saved.workspace.tabs.map((tab) => {
    if (tab.kind !== "sql" || tab.conn_id) return tab;
    const stamped = { ...tab, conn_id: connId };
    renamed.set(tabKey(tab), tabKey(stamped));
    return stamped;
  });
  if (renamed.size === 0) return saved;
  return rekeySaved(saved, tabs, renamed);
}

/** Diagram tabs saved as `er-diagram`, before the relation diagram rename,
 *  come back as `relation-diagram` tabs in the same pane. */
export function migrateDiagramTabs(saved: SavedWorkspace): SavedWorkspace {
  type Legacy = { kind: string; conn_id: string; id: number };
  const keyOf = (tab: StudioTab) => {
    const old = tab as unknown as Legacy;
    return old.kind === "er-diagram"
      ? `er-diagram:${old.conn_id}:${old.id}`
      : tabKey(tab);
  };
  const renamed = new Map<string, string>();
  const tabs = saved.workspace.tabs.map((tab) => {
    if ((tab as unknown as Legacy).kind !== "er-diagram") return tab;
    const next = { ...tab, kind: "relation-diagram" } as StudioTab;
    renamed.set(keyOf(tab), tabKey(next));
    return next;
  });
  const { nextErDiagramId, ...workspace } =
    saved.workspace as SavedWorkspace["workspace"] & {
      nextErDiagramId?: number;
    };
  if (renamed.size === 0 && nextErDiagramId === undefined) return saved;
  const moved: SavedWorkspace = {
    ...saved,
    workspace: {
      ...workspace,
      nextRelationDiagramId: workspace.nextRelationDiagramId ?? nextErDiagramId,
    },
  };
  return rekeySaved(moved, tabs, renamed, keyOf);
}

/** Query builder tabs saved with one clause list come back as one query. */
export function upgradeBuilderSetups(saved: SavedWorkspace): SavedWorkspace {
  if (!saved.queryBuilderSetups) return saved;
  return {
    ...saved,
    queryBuilderSetups: Object.fromEntries(
      Object.entries(saved.queryBuilderSetups).map(([k, v]) => [
        k,
        upgradeQueryBuilderSetup(v),
      ]),
    ),
  };
}

/** `saved` with `tabs` in place and every old key in `renamed` rewritten
 *  where a tab key is stored: the active tab, the pane layout and the
 *  saved editor text. */
function rekeySaved(
  saved: SavedWorkspace,
  tabs: StudioTab[],
  renamed: Map<string, string>,
  keyOf: (tab: StudioTab) => string = tabKey,
): SavedWorkspace {
  const rekey = (key: string) => renamed.get(key) ?? key;
  const rekeyLayout = (node: PaneNode): PaneNode =>
    node.type === "leaf"
      ? {
          ...node,
          tabKeys: node.tabKeys.map(rekey),
          activeTabKey: node.activeTabKey && rekey(node.activeTabKey),
        }
      : { ...node, children: node.children.map(rekeyLayout) };
  const { active } = saved.workspace;
  return {
    ...saved,
    workspace: {
      ...saved.workspace,
      tabs,
      active:
        active &&
        (tabs.find((t) => tabKey(t) === rekey(keyOf(active))) ?? active),
      layout: rekeyLayout(saved.workspace.layout),
    },
    sqlSeeds: Object.fromEntries(
      Object.entries(saved.sqlSeeds).map(([k, v]) => [rekey(k), v]),
    ),
    ...(saved.seedFilePaths
      ? {
          seedFilePaths: Object.fromEntries(
            Object.entries(saved.seedFilePaths).map(([k, v]) => [rekey(k), v]),
          ),
        }
      : {}),
  };
}

interface WorkspaceSnapshotV1 {
  version: 1;
  byConn: Record<string, SavedWorkspace>;
}

/** A connection's tabs plus their editor text and diagram layouts, or null
 *  with neither. Layouts alone keep an entry alive, with no tabs. */
export function savedWorkspaceOf(
  state: StudioStore,
  conn: ConnectionInfo,
): SavedWorkspace | null {
  const layouts = state.relationLayouts[conn.id];
  const relationLayouts =
    layouts && Object.keys(layouts).length > 0 ? layouts : undefined;
  const monitorSettings = state.monitorSettings[conn.id];
  const showSystemDatabases = state.showSystemDatabases[conn.id] === true;
  const found = state.workspaces[conn.id];
  const ws = found && found.tabs.length > 0 ? found : null;
  if (!ws && !relationLayouts && !monitorSettings && !showSystemDatabases)
    return null;
  if (!ws)
    return {
      workspace: found ?? DEFAULT_WORKSPACE,
      sqlSeeds: {},
      ...(relationLayouts ? { relationLayouts } : {}),
      ...(monitorSettings ? { monitorSettings } : {}),
      ...(showSystemDatabases ? { showSystemDatabases } : {}),
    };
  const sqlSeeds: Record<string, string> = {};
  const seedFilePaths: Record<string, string> = {};
  const compareSetups: Record<string, CompareSetup> = {};
  const aggregationSetups: Record<string, AggregationSetup> = {};
  const queryBuilderSetups: Record<string, QueryBuilderSetup> = {};
  for (const tab of ws.tabs) {
    const tk = tabKey(tab);
    const seed = state.sqlSeeds[tk];
    if (seed !== undefined) sqlSeeds[tk] = seed;
    const file = state.seedFilePaths[tk];
    if (file !== undefined) seedFilePaths[tk] = file;
    const setup = state.compareTabs[tk];
    if (setup) compareSetups[tk] = setup;
    const pipeline = state.aggregationTabs[tk];
    if (pipeline) aggregationSetups[tk] = pipeline;
    const query = state.queryBuilderTabs[tk];
    if (query) queryBuilderSetups[tk] = query;
  }
  return {
    workspace: ws,
    sqlSeeds,
    ...(Object.keys(seedFilePaths).length > 0 ? { seedFilePaths } : {}),
    ...(Object.keys(compareSetups).length > 0 ? { compareSetups } : {}),
    ...(Object.keys(aggregationSetups).length > 0 ? { aggregationSetups } : {}),
    ...(Object.keys(queryBuilderSetups).length > 0
      ? { queryBuilderSetups }
      : {}),
    ...(relationLayouts ? { relationLayouts } : {}),
    ...(monitorSettings ? { monitorSettings } : {}),
    ...(showSystemDatabases ? { showSystemDatabases } : {}),
  };
}

/** Build the full snapshot to persist — every currently-open connection
 *  that actually has tabs, re-keyed from its ephemeral `conn_id` to a
 *  stable identity so it can be matched up again after a restart. Tabs
 *  still waiting for a reconnect are kept too. */
export function buildWorkspaceSnapshot(
  state: StudioStore,
): WorkspaceSnapshotV1 {
  const byConn: Record<string, SavedWorkspace> = {
    ...state.pendingWorkspaceRestore,
  };
  for (const conn of state.open) {
    const key = fileKeyOf(state, conn);
    if (!key) continue;
    const saved = savedWorkspaceOf(state, conn);
    if (saved) byConn[key] = saved;
  }
  return { version: 1, byConn };
}

/** Debounced disk write — several store fields can change in a burst (e.g.
 *  every keystroke in a query editor updates `sqlSeeds`), and this is
 *  cheap to coalesce since only the LAST snapshot in a burst matters. */
let save_timer: ReturnType<typeof setTimeout> | null = null;
export function scheduleWorkspaceSave(getState: () => StudioStore): void {
  if (save_timer !== null) clearTimeout(save_timer);
  save_timer = setTimeout(() => {
    save_timer = null;
    void saveWorkspaceState(buildWorkspaceSnapshot(getState()));
  }, 800);
}

/** Load the last-saved snapshot at startup. Returns `{}` for a missing,
 *  corrupt, or pre-this-feature file — never throws. */
export async function loadPendingWorkspaceRestores(): Promise<
  Record<string, SavedWorkspace>
> {
  const raw = await loadWorkspaceState().catch(() => null);
  if (!raw || typeof raw !== "object") return {};
  const snap = raw as Partial<WorkspaceSnapshotV1>;
  if (snap.version !== 1 || !snap.byConn) return {};
  return Object.fromEntries(
    Object.entries(snap.byConn).map(([k, v]) => [
      k,
      upgradeBuilderSetups(migrateDiagramTabs(v)),
    ]),
  );
}
