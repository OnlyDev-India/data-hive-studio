import type { StoreApi } from "zustand";
import { closeConnection } from "../api/connection";
import type { ConnectionInfo } from "../api/types";
import type { StudioStore } from "./types";
import { tabKey } from "./tab-utils";
import { normalizeMonitorSettings } from "./monitor-settings";
import {
  claimKeyOf,
  fileKeyOf,
  rekeyCompareRefs,
  savedWorkspaceOf,
  stampLegacySqlTabs,
} from "./workspace-persistence";

type SetState = StoreApi<StudioStore>["setState"];

/** Whether `a`/`b` are the SAME connection, though each connect mints a
 *  fresh session id (spec 0032 AC-10): the same `conn_key` and the same read
 *  only flag. Two different saved entries for one target have different
 *  keys, so both open; a connection with no key (no file yet) never
 *  collapses. A read only session and a writable one are not the same:
 *  collapsing them would silently drop the flag you just turned on (or
 *  off). */
function sameConnection(a: ConnectionInfo, b: ConnectionInfo): boolean {
  if (!a.conn_key || a.conn_key !== b.conn_key) return false;
  return !!a.read_only === !!b.read_only;
}

export function connectionActions(set: SetState) {
  return {
    // Populated once at startup from the last-saved workspace snapshot (see
    // studio.tsx's bootstrap effect) and claimed one entry at a time below.
    pendingWorkspaceRestore: {},
    setPendingWorkspaceRestore(map: StudioStore["pendingWorkspaceRestore"]) {
      set({ pendingWorkspaceRestore: map });
    },
    pausedTabs: {},
    resumeTab(key: string) {
      set((state) => {
        if (!state.pausedTabs[key]) return {};
        const pausedTabs = { ...state.pausedTabs };
        delete pausedTabs[key];
        return { pausedTabs };
      });
    },
    openConn(conn: ConnectionInfo) {
      set((state) => {
        const dup = state.open.find(
          (c) => c.id !== conn.id && sameConnection(c, conn),
        );
        if (dup) {
          // Same connection is already open under a different session id —
          // switch to it instead of adding a duplicate tab, and release the
          // redundant backend session `conn` just opened.
          void closeConnection(conn.id);
          const recent = [
            dup,
            ...state.recent.filter((c) => c.id !== dup.id),
          ].slice(0, 8);
          return { activeId: dup.id, recent, view: "workspace" };
        }
        const open = [conn, ...state.open.filter((c) => c.id !== conn.id)];
        const recent = [
          conn,
          ...state.recent.filter((c) => c.id !== conn.id),
        ].slice(0, 8);

        // Claim this connection's saved tabs/layout/editor-text, filed under
        // its `conn_key` (not the ephemeral runtime id) by a previous
        // session — or, with nothing there yet, under the first of its
        // `claim_keys` that has an entry (spec 0032 AC-6, AC-8). One-shot:
        // the claimed entry leaves the pending bucket, so a second connect
        // later starts fresh rather than re-claiming stale state out from
        // under the first tab.
        const key = claimKeyOf(state.pendingWorkspaceRestore, conn);
        if (!key || !conn.conn_key) {
          return { open, recent, activeId: conn.id, view: "workspace" };
        }
        const pending = rekeyCompareRefs(
          stampLegacySqlTabs(state.pendingWorkspaceRestore[key], conn.id),
          [key, ...(conn.claim_keys ?? [])],
          conn.conn_key,
        );
        const pendingWorkspaceRestore = { ...state.pendingWorkspaceRestore };
        delete pendingWorkspaceRestore[key];
        const pausedTabs = { ...state.pausedTabs };
        for (const tab of pending.workspace.tabs) {
          if (tab.kind === "table" || tab.kind === "mongo")
            pausedTabs[tabKey(tab)] = true;
        }
        const relationLayouts = { ...state.relationLayouts };
        if (pending.relationLayouts)
          relationLayouts[conn.id] = pending.relationLayouts;
        const monitorSettings = { ...state.monitorSettings };
        if (pending.monitorSettings)
          monitorSettings[conn.id] = normalizeMonitorSettings(
            pending.monitorSettings,
          );
        const showSystemDatabases = { ...state.showSystemDatabases };
        if (pending.showSystemDatabases === true)
          showSystemDatabases[conn.id] = true;
        return {
          open,
          recent,
          activeId: conn.id,
          view: "workspace",
          workspaces: { ...state.workspaces, [conn.id]: pending.workspace },
          sqlSeeds: { ...state.sqlSeeds, ...pending.sqlSeeds },
          seedFilePaths: { ...state.seedFilePaths, ...pending.seedFilePaths },
          compareTabs: { ...state.compareTabs, ...pending.compareSetups },
          aggregationTabs: {
            ...state.aggregationTabs,
            ...pending.aggregationSetups,
          },
          queryBuilderTabs: {
            ...state.queryBuilderTabs,
            ...pending.queryBuilderSetups,
          },
          relationLayouts,
          monitorSettings,
          showSystemDatabases,
          pendingWorkspaceRestore,
          pausedTabs,
        };
      });
    },
    setActive(id: string) {
      set({ activeId: id });
    },
    closeConn(id: string) {
      set((state) => {
        const open = state.open.filter((c) => c.id !== id);
        // Keep its tabs so reconnecting the same target brings them back.
        // Nothing is kept for a connection with no key, or one whose saved
        // entry was deleted (spec 0032 AC-12).
        const closing = state.open.find((c) => c.id === id);
        const file_key = closing ? fileKeyOf(state, closing) : null;
        const saved = closing && file_key && savedWorkspaceOf(state, closing);
        const pendingWorkspaceRestore =
          saved && file_key
            ? { ...state.pendingWorkspaceRestore, [file_key]: saved }
            : state.pendingWorkspaceRestore;
        const relationLayouts = { ...state.relationLayouts };
        delete relationLayouts[id];
        const monitorSettings = { ...state.monitorSettings };
        delete monitorSettings[id];
        const showSystemDatabases = { ...state.showSystemDatabases };
        delete showSystemDatabases[id];
        if (open.length === 0) {
          const workspaces = { ...state.workspaces };
          delete workspaces[id];
          return {
            open,
            activeId: null,
            view: "home",
            workspaces,
            relationLayouts,
            monitorSettings,
            showSystemDatabases,
            pendingWorkspaceRestore,
            // The landing page shares the SAME left-panel state as a
            // connection's workspace — without this, disconnecting while
            // viewing Activity leaves the home screen stuck showing it too
            // (now scoped to nothing, since there's no connection left)
            // instead of the home sidebar the user actually lands on.
            leftPanelMode: "tables",
          };
        }
        return {
          open,
          activeId: state.activeId === id ? open[0].id : state.activeId,
          relationLayouts,
          monitorSettings,
          showSystemDatabases,
          pendingWorkspaceRestore,
        };
      });
    },
    /** Replace a connection in place (e.g. after it gains a saved file path). */
    updateConn(id: string, patch: Partial<ConnectionInfo>) {
      set((state) => {
        const open = state.open.map((c) =>
          c.id === id ? { ...c, ...patch } : c,
        );
        const recent = state.recent.map((c) =>
          c.id === id ? { ...c, ...patch } : c,
        );
        return { open, recent };
      });
    },
  };
}
