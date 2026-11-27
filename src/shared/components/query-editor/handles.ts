// Live editor handles by tab key, so the app wide assistant (spec 0029)
// can read an editor tab's text and selection without owning the tab. A
// tab registers while its editor is mounted.
import type { RefObject } from "react";
import type { QueryEditorHandle } from "./index";

const handles = new Map<string, RefObject<QueryEditorHandle | null>>();

/** Registers `tabKey`'s editor; the returned function unregisters it. */
export function registerEditorHandle(
  tabKey: string,
  ref: RefObject<QueryEditorHandle | null>,
): () => void {
  handles.set(tabKey, ref);
  return () => {
    if (handles.get(tabKey) === ref) handles.delete(tabKey);
  };
}

export function editorHandle(tabKey: string): QueryEditorHandle | null {
  return handles.get(tabKey)?.current ?? null;
}

/** The last run in a tab that failed: what `Fix with AI` sends (spec 0029
 *  AC-24). A later run that works clears it. */
export interface RunFailure {
  statement: string;
  error: string;
}

const failures = new Map<string, RunFailure>();

export function recordRunOutcome(
  tabKey: string,
  statement: string,
  error: string | null | undefined,
): void {
  if (error) failures.set(tabKey, { statement, error });
  else failures.delete(tabKey);
}

export function lastRunFailure(tabKey: string): RunFailure | null {
  return failures.get(tabKey) ?? null;
}
