// Opening and focusing for the agent (spec 0029 AC-11): the view moves only
// with Follow on and never while you are typing; otherwise what the agent
// opens stays in the background and your view is put back as it was.
import { useStudioStore } from "@/shared/store";
import { findOwnerLeaf } from "@/shared/store/pane-layout";
import { tabKey } from "@/shared/store/tab-utils";
import { mayFollow } from "./focus-guard";

export type AppActionAnswer =
  { ok: true; result: unknown } | { ok: false; error: string };

export function fail(error: string): AppActionAnswer {
  return { ok: false, error };
}

/** Brings `connId`'s workspace forward. */
export function showConnection(connId: string) {
  const s = useStudioStore.getState();
  if (s.activeId !== connId) s.setActive(connId);
  if (s.view !== "workspace") s.setView("workspace");
}

export function isOpen(connId: string): boolean {
  return useStudioStore.getState().open.some((c) => c.id === connId);
}

/** Runs `open` (any store open* action, which focuses what it opens) and
 *  then either shows it or puts your view back as it was. */
export function openFollowing(
  connId: string,
  open: () => void,
): AppActionAnswer {
  const before = useStudioStore.getState();
  const prevView = before.view;
  const prevActiveId = before.activeId;
  const prevTab = before.workspaces[connId]?.active ?? null;
  open();
  const tab = useStudioStore.getState().workspaces[connId]?.active ?? null;
  const key = tab ? tabKey(tab) : null;
  if (mayFollow()) {
    showConnection(connId);
    return { ok: true, result: { tab: key, background: false } };
  }
  const s = useStudioStore.getState();
  const ws = s.workspaces[connId];
  if (prevTab && ws) {
    const owner = findOwnerLeaf(ws.layout, tabKey(prevTab));
    if (owner) s.selectTab(connId, owner.id, prevTab);
  }
  if (prevActiveId !== null && prevActiveId !== s.activeId) {
    s.setActive(prevActiveId);
  }
  if (useStudioStore.getState().view !== prevView) s.setView(prevView);
  return { ok: true, result: { tab: key, background: true } };
}
