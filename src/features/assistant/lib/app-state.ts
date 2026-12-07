// What the webview reports with each chat message (spec 0029 AC-7): the
// open connections, their tabs and which one is active. Rust adds the saved
// connections, matches each open one to its saved entries by the target it
// recorded at connect, applies access levels and renders the block, so
// nothing here decides what the agent may see (spec 0030). Never editor text or grid values.
import type { AiAppStateIn } from "@/shared/api/ai";
import { useStudioStore } from "@/shared/store";
import { tabKey, tabLabel, type StudioTab } from "@/shared/store/tab-utils";

/** The object a tab shows, when it shows one. */
function tabObject(tab: StudioTab): string | null {
  switch (tab.kind) {
    case "table":
      return tab.name;
    case "mongo":
    case "aggregation":
      return tab.collection;
    default:
      return null;
  }
}

/** The database a tab works in, when it names one. */
export function tabDatabase(tab: StudioTab | null): string | null {
  if (!tab) return null;
  switch (tab.kind) {
    case "table":
    case "relation-diagram":
      return tab.database ?? null;
    case "mongo":
    case "mongo-console":
    case "aggregation":
      return tab.database;
    default:
      return null;
  }
}

export function buildAppState(): AiAppStateIn {
  const s = useStudioStore.getState();
  const onWorkspace = s.view === "workspace" && s.open.length > 0;
  return {
    active_conn_id: onWorkspace ? s.activeId : null,
    open: s.open.map((conn) => {
      const ws = s.workspaces[conn.id];
      const active = ws?.active ?? null;
      return {
        conn_id: conn.id,
        database: tabDatabase(active),
        tabs: (ws?.tabs ?? []).map((t) => ({
          id: tabKey(t),
          kind: t.kind,
          title: tabLabel(t),
          object: tabObject(t),
          agent: false,
        })),
        active_tab: active ? tabKey(active) : null,
      };
    }),
  };
}
