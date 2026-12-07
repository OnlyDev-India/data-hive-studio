import type { StoreApi } from "zustand";
import type { GridFilter } from "@/shared/components/data-grid/types";
import { tabEquals, tabKey, type StudioTab } from "./tab-utils";
import { useRelationGraphs } from "./relation-graphs";
import type { TableRef } from "../api/types";
import {
  normalizeMonitorSettings,
  type MonitorSettings,
} from "./monitor-settings";
import {
  DEFAULT_AGGREGATION_SETUP,
  DEFAULT_QUERY_BUILDER_SETUP,
  EMPTY_COMPARE_SETUP,
  selectQuery,
  type AggregationSetup,
  type QueryBuilderSetup,
  type SqlTarget,
  type PaneMode,
  type StudioStore,
  type WorkspaceTabs,
  type XY,
} from "./types";
import {
  addKeyToLeaf,
  allLeaves,
  emptyLeaf,
  findLeaf,
  findOwnerLeaf,
  insertSplit,
  newPaneId,
  removeKeyFromLayout,
  replaceNode,
  type PaneSplit,
} from "./pane-layout";

type SetState = StoreApi<StudioStore>["setState"];
type GetState = StoreApi<StudioStore>["getState"];

export const DEFAULT_WORKSPACE: WorkspaceTabs = {
  tabs: [],
  active: null,
  nextSqlId: 0,
  nextNewTableId: 0,
  nextTableId: 0,
  nextMongoTabId: 0,
  paneModes: {},
  layout: emptyLeaf("root"),
  focusedPaneId: "root",
};

const getWs = (
  workspaces: Record<string, WorkspaceTabs>,
  connId: string,
): WorkspaceTabs => workspaces[connId] ?? DEFAULT_WORKSPACE;

const putWs = (
  workspaces: Record<string, WorkspaceTabs>,
  connId: string,
  next: WorkspaceTabs,
): Record<string, WorkspaceTabs> => ({ ...workspaces, [connId]: next });

/** Insert `tab` (already added to `cur.tabs`) into `paneId` if given and
 *  still a real leaf, otherwise the currently-focused pane, making it that
 *  pane's — and the workspace's — active tab, and focusing it. Every
 *  `open*` action funnels through this so new tabs land in whichever pane
 *  the user actually triggered the action from (an explicit `paneId`, e.g.
 *  a specific pane's own "+" button — see `PaneView`'s `LeafPaneView`) or,
 *  absent that, whichever pane was most recently interacted with. Falls
 *  back to the first leaf if neither is a real leaf (stale id). */
function addTabToFocusedPane(
  cur: WorkspaceTabs,
  tab: StudioTab,
  paneId?: string,
): WorkspaceTabs {
  const key = tabKey(tab);
  const requested = paneId && findLeaf(cur.layout, paneId) ? paneId : undefined;
  const focusedId =
    requested ??
    (findLeaf(cur.layout, cur.focusedPaneId)
      ? cur.focusedPaneId
      : (allLeaves(cur.layout)[0]?.id ?? cur.focusedPaneId));
  return {
    ...cur,
    layout: addKeyToLeaf(cur.layout, focusedId, key),
    focusedPaneId: focusedId,
    active: tab,
  };
}

/** Make `tab` (which must already be present in `cur.tabs`) the active tab
 *  of whichever leaf currently owns it, and focus that leaf. Used by
 *  singleton-tab opens (Activity) that may already exist elsewhere. */
function focusExistingTab(cur: WorkspaceTabs, tab: StudioTab): WorkspaceTabs {
  const owner = findOwnerLeaf(cur.layout, tabKey(tab));
  if (!owner) return addTabToFocusedPane(cur, tab);
  return {
    ...cur,
    layout: addKeyToLeaf(cur.layout, owner.id, tabKey(tab)),
    focusedPaneId: owner.id,
    active: tab,
  };
}

/** Bulk-close helper behind "close all / to the left / to the right".
 *  `anchor` is the tab the action was invoked on (ignored for 'all'). For
 *  'left'/'right' this is scoped to the anchor's OWN pane (matches VS
 *  Code) — tabs in other split panes are untouched. 'all' resets the whole
 *  layout back to a single empty pane. */
function bulkCloseTabs(
  set: SetState,
  connId: string,
  anchor: StudioTab | null,
  side: "all" | "left" | "right",
) {
  set((state) => {
    const cur = state.workspaces[connId];
    if (!cur) return state;

    if (side === "all") {
      if (cur.tabs.length === 0) return state;
      return {
        workspaces: putWs(state.workspaces, connId, {
          ...cur,
          tabs: [],
          active: null,
          paneModes: {},
          layout: emptyLeaf("root"),
          focusedPaneId: "root",
        }),
      };
    }

    if (!anchor) return state;
    const owner = findOwnerLeaf(cur.layout, tabKey(anchor));
    if (!owner) return state;
    const anchorIdx = owner.tabKeys.indexOf(tabKey(anchor));
    if (anchorIdx < 0) return state;
    const keep = (i: number) =>
      side === "left" ? i >= anchorIdx : i <= anchorIdx;

    const keptKeys: string[] = [];
    const removedKeys: string[] = [];
    owner.tabKeys.forEach((k, i) => (keep(i) ? keptKeys : removedKeys).push(k));
    if (removedKeys.length === 0) return state;

    const activeTabKey =
      owner.activeTabKey && keptKeys.includes(owner.activeTabKey)
        ? owner.activeTabKey
        : tabKey(anchor);
    const layout = replaceNode(cur.layout, owner.id, (n) =>
      n.type === "leaf" ? { ...n, tabKeys: keptKeys, activeTabKey } : n,
    );
    const removedSet = new Set(removedKeys);
    const tabs = cur.tabs.filter((t) => !removedSet.has(tabKey(t)));
    const focusedLeaf = findLeaf(layout, cur.focusedPaneId);
    const active = focusedLeaf?.activeTabKey
      ? (tabs.find((t) => tabKey(t) === focusedLeaf.activeTabKey) ?? null)
      : cur.active && !removedSet.has(tabKey(cur.active))
        ? cur.active
        : null;
    const paneModes = { ...cur.paneModes };
    for (const k of removedKeys) delete paneModes[k];

    return {
      workspaces: putWs(state.workspaces, connId, {
        ...cur,
        tabs,
        active,
        layout,
        paneModes,
      }),
    };
  });
}

// Every open request creates a fresh tab instance, so the same table can be
// open in several tabs at once (each with its own data/schema mode).
function withNewTableTab(
  cur: WorkspaceTabs,
  name: string,
  mode?: "data" | "schema",
  initialFilters?: GridFilter[],
  database?: string,
  schema?: string,
): WorkspaceTabs {
  const tab: StudioTab = {
    kind: "table",
    name,
    tabId: cur.nextTableId,
    ...(initialFilters && initialFilters.length > 0 ? { initialFilters } : {}),
    ...(database !== undefined ? { database } : {}),
    ...(schema !== undefined ? { schema } : {}),
  };
  const paneModes =
    mode === undefined
      ? cur.paneModes
      : { ...cur.paneModes, [tabKey(tab)]: mode };
  return addTabToFocusedPane(
    {
      ...cur,
      tabs: [...cur.tabs, tab],
      nextTableId: cur.nextTableId + 1,
      paneModes,
    },
    tab,
  );
}

export function workspaceActions(set: SetState, get: GetState) {
  // Opening (or jumping to) a tab always means "go look at this tab" — but
  // the connection's Home/landing screen (`view: "home"`) is a separate
  // piece of top-level state that nothing here otherwise touches, so a tab
  // opened while Home is showing (e.g. from the command palette) used to
  // land in the workspace with no visible change: the new tab was there,
  // `active` pointed at it, but `WorkspaceContent` stayed hidden behind
  // Home. Every action that opens or focuses a tab goes through this
  // instead of `set` directly so it also switches to the workspace view.
  const openTab = (updater: (state: StudioStore) => Partial<StudioStore>) => {
    set((state) => ({ ...updater(state), view: "workspace" }));
  };
  return {
    openTable(
      connId: string,
      name: string,
      initialFilters?: GridFilter[],
      database?: string,
      schema?: string,
    ) {
      openTab((state) => ({
        workspaces: putWs(
          state.workspaces,
          connId,
          withNewTableTab(
            getWs(state.workspaces, connId),
            name,
            undefined,
            initialFilters,
            database,
            schema,
          ),
        ),
      }));
    },
    openStructure(
      connId: string,
      name: string,
      database?: string,
      schema?: string,
    ) {
      openTab((state) => ({
        workspaces: putWs(
          state.workspaces,
          connId,
          withNewTableTab(
            getWs(state.workspaces, connId),
            name,
            "schema",
            undefined,
            database,
            schema,
          ),
        ),
      }));
    },
    /** Singleton Activity tab: focus it if present, else create + select. */
    openActivityTab(connId: string) {
      openTab((state) => {
        const cur = getWs(state.workspaces, connId);
        const existing = cur.tabs.find((t) => t.kind === "activity");
        if (existing) {
          return {
            workspaces: putWs(
              state.workspaces,
              connId,
              focusExistingTab(cur, existing),
            ),
          };
        }
        const tab: StudioTab = { kind: "activity" };
        return {
          workspaces: putWs(
            state.workspaces,
            connId,
            addTabToFocusedPane({ ...cur, tabs: [...cur.tabs, tab] }, tab),
          ),
        };
      });
    },
    /** Singleton Users & Privileges tab: focus it if present, else create + select. */
    openRolesTab(connId: string) {
      openTab((state) => {
        const cur = getWs(state.workspaces, connId);
        const existing = cur.tabs.find((t) => t.kind === "roles");
        if (existing) {
          return {
            workspaces: putWs(
              state.workspaces,
              connId,
              focusExistingTab(cur, existing),
            ),
          };
        }
        const tab: StudioTab = { kind: "roles" };
        return {
          workspaces: putWs(
            state.workspaces,
            connId,
            addTabToFocusedPane({ ...cur, tabs: [...cur.tabs, tab] }, tab),
          ),
        };
      });
    },
    /** Singleton server monitor tab: focus it if present, else create + select. */
    openMonitor(connId: string) {
      openTab((state) => {
        const cur = getWs(state.workspaces, connId);
        const existing = cur.tabs.find((t) => t.kind === "monitor");
        if (existing) {
          return {
            workspaces: putWs(
              state.workspaces,
              connId,
              focusExistingTab(cur, existing),
            ),
          };
        }
        const tab: StudioTab = { kind: "monitor" };
        return {
          workspaces: putWs(
            state.workspaces,
            connId,
            addTabToFocusedPane({ ...cur, tabs: [...cur.tabs, tab] }, tab),
          ),
        };
      });
    },
    monitorSettings: {},
    setMonitorSettings(connId: string, patch: Partial<MonitorSettings>) {
      set((state) => ({
        monitorSettings: {
          ...state.monitorSettings,
          [connId]: normalizeMonitorSettings({
            ...state.monitorSettings[connId],
            ...patch,
          }),
        },
      }));
    },
    showSystemDatabases: {},
    setShowSystemDatabases(connId: string, show: boolean) {
      set((state) => {
        const next = { ...state.showSystemDatabases };
        if (show) next[connId] = true;
        else delete next[connId];
        return { showSystemDatabases: next };
      });
    },
    openCompare(connId: string, left?: TableRef) {
      openTab((state) => {
        const cur = getWs(state.workspaces, connId);
        const id = cur.nextCompareId ?? 0;
        const tab: StudioTab = { kind: "compare", conn_id: connId, id };
        const next = addTabToFocusedPane(
          { ...cur, tabs: [...cur.tabs, tab], nextCompareId: id + 1 },
          tab,
        );
        return {
          workspaces: putWs(state.workspaces, connId, next),
          compareTabs: {
            ...state.compareTabs,
            [tabKey(tab)]: { ...EMPTY_COMPARE_SETUP, left: left ?? null },
          },
        };
      });
    },
    openAggregation(
      connId: string,
      database: string,
      collection: string,
      seedMatch?: string | null,
      init?: Partial<AggregationSetup>,
    ) {
      openTab((state) => {
        const cur = getWs(state.workspaces, connId);
        const id = cur.nextAggregationId ?? 0;
        const tab: StudioTab = {
          kind: "aggregation",
          conn_id: connId,
          database,
          collection,
          id,
        };
        const next = addTabToFocusedPane(
          { ...cur, tabs: [...cur.tabs, tab], nextAggregationId: id + 1 },
          tab,
        );
        const stages = seedMatch
          ? [
              {
                id: crypto.randomUUID(),
                op: "$match",
                body: seedMatch,
                enabled: true,
                collapsed: false,
                view: "json" as const,
                note: null,
                title: null,
              },
            ]
          : [];
        return {
          workspaces: putWs(state.workspaces, connId, next),
          aggregationTabs: {
            ...state.aggregationTabs,
            [tabKey(tab)]: { ...DEFAULT_AGGREGATION_SETUP, stages, ...init },
          },
        };
      });
    },
    openQueryBuilder(connId: string, init?: Partial<QueryBuilderSetup>) {
      openTab((state) => {
        const cur = getWs(state.workspaces, connId);
        const id = cur.nextQueryBuilderId ?? 0;
        const tab: StudioTab = { kind: "query-builder", conn_id: connId, id };
        const query = selectQuery();
        const next = addTabToFocusedPane(
          { ...cur, tabs: [...cur.tabs, tab], nextQueryBuilderId: id + 1 },
          tab,
        );
        return {
          workspaces: putWs(state.workspaces, connId, next),
          queryBuilderTabs: {
            ...state.queryBuilderTabs,
            [tabKey(tab)]: {
              ...DEFAULT_QUERY_BUILDER_SETUP,
              queries: [query],
              picked_query_ids: [query.id],
              ...init,
            },
          },
        };
      });
    },
    openRelationDiagram(
      connId: string,
      opts: Parameters<StudioStore["openRelationDiagram"]>[1] = {},
    ) {
      const { schema, focusTable } = opts;
      let key = "";
      openTab((state) => {
        const cur = getWs(state.workspaces, connId);
        const conn = state.open.find((c) => c.id === connId);
        const database =
          opts.database ?? (conn?.kind === "mongodb" ? conn.name : undefined);
        const existing = cur.tabs.find(
          (t) =>
            t.kind === "relation-diagram" &&
            t.database === database &&
            t.schema === schema,
        );
        if (existing) {
          key = tabKey(existing);
          return {
            workspaces: putWs(
              state.workspaces,
              connId,
              focusExistingTab(cur, existing),
            ),
          };
        }
        const id = cur.nextRelationDiagramId ?? 0;
        const tab: StudioTab = {
          kind: "relation-diagram",
          conn_id: connId,
          ...(database !== undefined ? { database } : {}),
          ...(schema !== undefined ? { schema } : {}),
          id,
        };
        key = tabKey(tab);
        const next = addTabToFocusedPane(
          { ...cur, tabs: [...cur.tabs, tab], nextRelationDiagramId: id + 1 },
          tab,
        );
        return { workspaces: putWs(state.workspaces, connId, next) };
      });
      if (focusTable && key)
        useRelationGraphs.getState().requestFocus(key, focusTable, schema);
    },
    setRelationDiagramTarget(
      connId: string,
      id: number,
      target: { database?: string; schema?: string },
    ) {
      set((state) => {
        const cur = getWs(state.workspaces, connId);
        const tab = cur.tabs.find(
          (t) => t.kind === "relation-diagram" && t.id === id,
        );
        if (!tab || tab.kind !== "relation-diagram") return state;
        const conn = state.open.find((c) => c.id === connId);
        // Postgres files its own database as undefined, like the sidebar.
        const database =
          conn?.kind !== "mongodb" && target.database === conn?.name
            ? undefined
            : target.database;
        const { schema } = target;
        if (tab.database === database && tab.schema === schema) return state;
        const other = cur.tabs.find(
          (t) =>
            t.kind === "relation-diagram" &&
            t.id !== id &&
            t.database === database &&
            t.schema === schema,
        );
        if (other)
          return {
            workspaces: putWs(
              state.workspaces,
              connId,
              focusExistingTab(cur, other),
            ),
          };
        const next: StudioTab = {
          kind: "relation-diagram",
          conn_id: tab.conn_id,
          ...(database !== undefined ? { database } : {}),
          ...(schema !== undefined ? { schema } : {}),
          id: tab.id,
        };
        return {
          workspaces: putWs(state.workspaces, connId, {
            ...cur,
            tabs: cur.tabs.map((t) => (t === tab ? next : t)),
            active:
              cur.active && tabEquals(cur.active, tab) ? next : cur.active,
          }),
        };
      });
    },
    relationLayouts: {},
    setRelationLayout(
      connId: string,
      key: string,
      positions: Record<string, XY> | null,
    ) {
      set((state) => {
        const layouts = { ...state.relationLayouts[connId] };
        if (positions) layouts[key] = positions;
        else if (key in layouts) delete layouts[key];
        else return state;
        const relationLayouts = { ...state.relationLayouts };
        // An empty map must not keep a snapshot entry alive.
        if (Object.keys(layouts).length > 0) relationLayouts[connId] = layouts;
        else delete relationLayouts[connId];
        return { relationLayouts };
      });
    },
    compareTabs: {},
    setCompareSetup(key: string, setup: StudioStore["compareTabs"][string]) {
      set((state) => ({
        compareTabs: { ...state.compareTabs, [key]: setup },
      }));
    },
    aggregationTabs: {},
    setAggregationSetup(
      key: string,
      setup: StudioStore["aggregationTabs"][string],
    ) {
      set((state) => ({
        aggregationTabs: { ...state.aggregationTabs, [key]: setup },
      }));
    },
    queryBuilderTabs: {},
    setQueryBuilderSetup(
      key: string,
      setup: StudioStore["queryBuilderTabs"][string],
    ) {
      set((state) => ({
        queryBuilderTabs: { ...state.queryBuilderTabs, [key]: setup },
      }));
    },
    setAggregationCollection(
      connId: string,
      id: number,
      database: string,
      collection: string,
    ) {
      set((state) => {
        const cur = getWs(state.workspaces, connId);
        const tab = cur.tabs.find(
          (t) => t.kind === "aggregation" && t.id === id,
        );
        if (
          !tab ||
          tab.kind !== "aggregation" ||
          (tab.database === database && tab.collection === collection)
        )
          return state;
        const next: StudioTab = { ...tab, database, collection };
        const key = tabKey(tab);
        const old = state.aggregationTabs[key] ?? DEFAULT_AGGREGATION_SETUP;
        return {
          workspaces: putWs(state.workspaces, connId, {
            ...cur,
            tabs: cur.tabs.map((t) => (t === tab ? next : t)),
            active:
              cur.active && tabEquals(cur.active, tab) ? next : cur.active,
          }),
          // A new pipeline that keeps the tab's preview settings.
          aggregationTabs: {
            ...state.aggregationTabs,
            [key]: {
              ...old,
              stages: [],
              selected_stage_id: null,
              file_path: null,
              saved_text: null,
            },
          },
        };
      });
    },
    openSql(
      connId: string,
      seedText?: string,
      seedFilePath?: string,
      paneId?: string,
      target?: SqlTarget,
      runOnOpen?: boolean,
    ) {
      openTab((state) => {
        const cur = getWs(state.workspaces, connId);
        const tab: StudioTab = {
          kind: "sql",
          id: cur.nextSqlId,
          conn_id: connId,
        };
        const next = addTabToFocusedPane(
          {
            ...cur,
            tabs: [...cur.tabs, tab],
            nextSqlId: cur.nextSqlId + 1,
          },
          tab,
          paneId,
        );
        return {
          workspaces: putWs(state.workspaces, connId, next),
          // Optional initial text for the new editor (e.g. pending edits
          // rendered as SQL, or a picked file's contents); the tab consumes
          // the seed on mount.
          ...(seedText !== undefined
            ? { sqlSeeds: { ...state.sqlSeeds, [tabKey(tab)]: seedText } }
            : {}),
          // Only set when the seed came from a real file — marks it as
          // already-saved instead of unsaved new work.
          ...(seedFilePath !== undefined
            ? {
                seedFilePaths: {
                  ...state.seedFilePaths,
                  [tabKey(tab)]: seedFilePath,
                },
              }
            : {}),
          ...(target
            ? { sqlTargets: { ...state.sqlTargets, [tabKey(tab)]: target } }
            : {}),
          ...(runOnOpen
            ? { runOnOpen: { ...state.runOnOpen, [tabKey(tab)]: true as const } }
            : {}),
        };
      });
    },
    openMongo(
      connId: string,
      database: string,
      collection: string,
      initialFilter?: string,
    ) {
      openTab((state) => {
        const cur = getWs(state.workspaces, connId);
        const tab: StudioTab = {
          kind: "mongo",
          conn_id: connId,
          database,
          collection,
          tabId: cur.nextMongoTabId,
          ...(initialFilter ? { initialFilter } : {}),
        };
        return {
          workspaces: putWs(
            state.workspaces,
            connId,
            addTabToFocusedPane(
              {
                ...cur,
                tabs: [...cur.tabs, tab],
                nextMongoTabId: cur.nextMongoTabId + 1,
              },
              tab,
            ),
          ),
        };
      });
    },
    openNewTable(connId: string, paneId?: string, target?: SqlTarget) {
      openTab((state) => {
        const cur = getWs(state.workspaces, connId);
        const tab: StudioTab = { kind: "new-table", id: cur.nextNewTableId };
        return {
          ...(target
            ? {
                newTableTargets: {
                  ...state.newTableTargets,
                  [tabKey(tab)]: target,
                },
              }
            : {}),
          workspaces: putWs(
            state.workspaces,
            connId,
            addTabToFocusedPane(
              {
                ...cur,
                tabs: [...cur.tabs, tab],
                nextNewTableId: cur.nextNewTableId + 1,
              },
              tab,
              paneId,
            ),
          ),
        };
      });
    },
    /** MongoDB console per connection, one new tab each call (like SQL
     *  editors). `database` is the console's initial db context. */
    openMongoConsole(
      connId: string,
      database: string,
      seedText?: string,
      seedFilePath?: string,
      paneId?: string,
      runOnOpen?: boolean,
    ) {
      openTab((state) => {
        const cur = getWs(state.workspaces, connId);
        const tab: StudioTab = {
          kind: "mongo-console",
          conn_id: connId,
          database,
          id: cur.nextMongoTabId,
        };
        const next = addTabToFocusedPane(
          {
            ...cur,
            tabs: [...cur.tabs, tab],
            nextMongoTabId: cur.nextMongoTabId + 1,
          },
          tab,
          paneId,
        );
        return {
          workspaces: putWs(state.workspaces, connId, next),
          // Same one-shot seed mechanism as openSql (e.g. opening a picked
          // .js file); the tab consumes it on mount.
          ...(seedText !== undefined
            ? { sqlSeeds: { ...state.sqlSeeds, [tabKey(tab)]: seedText } }
            : {}),
          ...(seedFilePath !== undefined
            ? {
                seedFilePaths: {
                  ...state.seedFilePaths,
                  [tabKey(tab)]: seedFilePath,
                },
              }
            : {}),
          ...(runOnOpen
            ? { runOnOpen: { ...state.runOnOpen, [tabKey(tab)]: true as const } }
            : {}),
        };
      });
    },
    selectTab(connId: string, paneId: string, tab: StudioTab) {
      openTab((state) => {
        const cur = state.workspaces[connId];
        if (!cur) return state;
        const layout = replaceNode(cur.layout, paneId, (n) =>
          n.type === "leaf" ? { ...n, activeTabKey: tabKey(tab) } : n,
        );
        return {
          workspaces: putWs(state.workspaces, connId, {
            ...cur,
            layout,
            focusedPaneId: paneId,
            active: tab,
          }),
        };
      });
    },
    focusFileTab(connId: string, path: string) {
      const s = get();
      const cur = s.workspaces[connId];
      const tab = cur?.tabs.find((t) => s.seedFilePaths[tabKey(t)] === path);
      const owner = tab && findOwnerLeaf(cur.layout, tabKey(tab));
      if (!tab || !owner) return false;
      s.selectTab(connId, owner.id, tab);
      return true;
    },
    setAgentOwner(connId: string, key: string, owner: string | null) {
      set((state) => {
        const cur = state.workspaces[connId];
        const tab = cur?.tabs.find((t) => tabKey(t) === key);
        if (!cur || !tab) return state;
        if (tab.kind !== "sql" && tab.kind !== "mongo-console") return state;
        if ((tab.agentOwner ?? null) === owner) return state;
        const next: StudioTab = { ...tab, agentOwner: owner ?? undefined };
        if (!owner) delete next.agentOwner;
        return {
          workspaces: putWs(state.workspaces, connId, {
            ...cur,
            tabs: cur.tabs.map((t) => (t === tab ? next : t)),
            active: cur.active && tabEquals(cur.active, tab) ? next : cur.active,
          }),
        };
      });
    },
    closeTab(connId: string, tab: StudioTab) {
      set((state) => {
        const cur = state.workspaces[connId];
        if (!cur) return state;
        const idx = cur.tabs.findIndex((t) => tabEquals(t, tab));
        if (idx < 0) return state;
        const tabs = cur.tabs.filter((t) => !tabEquals(t, tab));
        const key = tabKey(tab);
        const layout = removeKeyFromLayout(cur.layout, key, () =>
          emptyLeaf("root"),
        );
        const focusedPaneId = findLeaf(layout, cur.focusedPaneId)
          ? cur.focusedPaneId
          : (allLeaves(layout)[0]?.id ?? cur.focusedPaneId);
        const focusedLeaf = findLeaf(layout, focusedPaneId);
        const active = focusedLeaf?.activeTabKey
          ? (tabs.find((t) => tabKey(t) === focusedLeaf.activeTabKey) ?? null)
          : null;
        const paneModes = { ...cur.paneModes };
        delete paneModes[key];
        const sqlSeeds = { ...state.sqlSeeds };
        delete sqlSeeds[key];
        const seedFilePaths = { ...state.seedFilePaths };
        delete seedFilePaths[key];
        const sqlTargets = { ...state.sqlTargets };
        delete sqlTargets[key];
        const runOnOpen = { ...state.runOnOpen };
        delete runOnOpen[key];
        const newTableTargets = { ...state.newTableTargets };
        delete newTableTargets[key];
        const compareTabs = { ...state.compareTabs };
        delete compareTabs[key];
        const aggregationTabs = { ...state.aggregationTabs };
        delete aggregationTabs[key];
        const queryBuilderTabs = { ...state.queryBuilderTabs };
        delete queryBuilderTabs[key];
        return {
          workspaces: putWs(state.workspaces, connId, {
            ...cur,
            tabs,
            active,
            layout,
            focusedPaneId,
            paneModes,
          }),
          sqlSeeds,
          seedFilePaths,
          sqlTargets,
          runOnOpen,
          newTableTargets,
          compareTabs,
          aggregationTabs,
          queryBuilderTabs,
        };
      });
    },
    movePaneTab(
      connId: string,
      tab: StudioTab,
      toPaneId: string,
      toIndex: number,
    ) {
      set((state) => {
        const cur = state.workspaces[connId];
        if (!cur) return state;
        const key = tabKey(tab);
        const fromLeaf = findOwnerLeaf(cur.layout, key);
        if (!fromLeaf) return state;

        if (fromLeaf.id === toPaneId) {
          // Same-pane reorder — pure splice within this leaf's tabKeys.
          const from = fromLeaf.tabKeys.indexOf(key);
          if (from < 0) return state;
          const clamped = Math.max(
            0,
            Math.min(toIndex, fromLeaf.tabKeys.length - 1),
          );
          if (clamped === from) return state;
          const tabKeys = [...fromLeaf.tabKeys];
          const [moved] = tabKeys.splice(from, 1);
          tabKeys.splice(clamped, 0, moved);
          const layout = replaceNode(cur.layout, fromLeaf.id, (n) =>
            n.type === "leaf" ? { ...n, tabKeys } : n,
          );
          return {
            workspaces: putWs(state.workspaces, connId, {
              ...cur,
              layout,
              focusedPaneId: fromLeaf.id,
              active: tab,
            }),
          };
        }

        // Cross-pane relocate — remove from source, insert into target.
        const removed = removeKeyFromLayout(cur.layout, key, () =>
          emptyLeaf("root"),
        );
        const targetLeaf = findLeaf(removed, toPaneId);
        if (!targetLeaf) return state;
        const clamped = Math.max(
          0,
          Math.min(toIndex, targetLeaf.tabKeys.length),
        );
        const tabKeys = [...targetLeaf.tabKeys];
        tabKeys.splice(clamped, 0, key);
        const layout = replaceNode(removed, toPaneId, (n) =>
          n.type === "leaf" ? { ...n, tabKeys, activeTabKey: key } : n,
        );
        return {
          workspaces: putWs(state.workspaces, connId, {
            ...cur,
            layout,
            focusedPaneId: toPaneId,
            active: tab,
          }),
        };
      });
    },
    splitPane(
      connId: string,
      targetPaneId: string,
      tab: StudioTab,
      edge: "left" | "right" | "top" | "bottom",
    ) {
      set((state) => {
        const cur = state.workspaces[connId];
        if (!cur) return state;
        const key = tabKey(tab);
        const targetLeaf = findLeaf(cur.layout, targetPaneId);
        if (!targetLeaf) return state;
        // Splitting a pane using its own only tab is meaningless.
        if (targetLeaf.tabKeys.length === 1 && targetLeaf.tabKeys[0] === key) {
          return state;
        }
        const direction: PaneSplit["direction"] =
          edge === "left" || edge === "right" ? "horizontal" : "vertical";
        const before = edge === "left" || edge === "top";
        const newLeafId = newPaneId();
        // Remove the tab from its CURRENT owner first — which may be
        // `targetLeaf` itself (self-split, or a tab a live cross-pane
        // strip-hover already relocated into this pane before the user
        // reached an edge). Doing this before inserting the split avoids
        // a transient state where the key exists in two leaves at once:
        // inserting first and removing after depends on which leaf a
        // depth-first search happens to visit first, which silently
        // undid "left"/"top" splits (the brand-new leaf sorts first in
        // that case, so it lost its only tab immediately).
        const withoutKey = removeKeyFromLayout(cur.layout, key, () =>
          emptyLeaf("root"),
        );
        const layout = insertSplit(
          withoutKey,
          targetPaneId,
          { type: "leaf", id: newLeafId, tabKeys: [key], activeTabKey: key },
          direction,
          before,
        );
        return {
          workspaces: putWs(state.workspaces, connId, {
            ...cur,
            layout,
            focusedPaneId: newLeafId,
            active: tab,
          }),
        };
      });
    },
    focusPane(connId: string, paneId: string) {
      set((state) => {
        const cur = state.workspaces[connId];
        if (!cur) return state;
        const leaf = findLeaf(cur.layout, paneId);
        if (!leaf) return state;
        const active = leaf.activeTabKey
          ? (cur.tabs.find((t) => tabKey(t) === leaf.activeTabKey) ?? null)
          : null;
        return {
          workspaces: putWs(state.workspaces, connId, {
            ...cur,
            focusedPaneId: paneId,
            active,
          }),
        };
      });
    },
    resizeSplit(connId: string, splitId: string, sizes: number[]) {
      set((state) => {
        const cur = state.workspaces[connId];
        if (!cur) return state;
        const layout = replaceNode(cur.layout, splitId, (n) =>
          n.type === "split" ? { ...n, sizes } : n,
        );
        if (layout === cur.layout) return state;
        return {
          workspaces: putWs(state.workspaces, connId, { ...cur, layout }),
        };
      });
    },
    closeAllTabs(connId: string) {
      bulkCloseTabs(set, connId, null, "all");
    },
    closeToLeft(connId: string, tab: StudioTab) {
      bulkCloseTabs(set, connId, tab, "left");
    },
    closeToRight(connId: string, tab: StudioTab) {
      bulkCloseTabs(set, connId, tab, "right");
    },
    setPaneMode(connId: string, tabKey: string, mode: PaneMode) {
      set((state) => {
        const cur = state.workspaces[connId];
        if (!cur) return state;
        return {
          workspaces: putWs(state.workspaces, connId, {
            ...cur,
            paneModes: { ...cur.paneModes, [tabKey]: mode },
          }),
        };
      });
    },
  };
}
