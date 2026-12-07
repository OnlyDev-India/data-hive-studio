import { useEffect, useRef } from "react";
import { aiTabRun } from "@/shared/api/ai";
import type { QueryChunk } from "@/shared/api/streaming";
import type { QueryResult } from "@/shared/api/types";
import {
  AGENT_ROWS,
  failed,
  listenAgentRuns,
  takeAgentRun,
  type AgentRunRequest,
} from "@/shared/components/query-editor/agent-runs";
import { useStudioStore } from "@/shared/store";
import { tabKey as keyOf } from "@/shared/store/tab-utils";

/** Takes the place of the tab's own stream call for an agent run; the tab
 *  passes the database and schema it would run on. */
export type AgentRunner = (
  runId: string | null,
  onChunk: (chunk: QueryChunk) => void,
  database: string | null,
  schema: string | null,
) => Promise<QueryResult>;

/** Whether `tabKey` is `connId`'s agent tab. A tab restored from an earlier
 *  launch names an old connection id, so it reads as a normal tab. */
export function useIsAgentTab(connId: string, tabKey: string): boolean {
  return useStudioStore(
    (s) =>
      s.workspaces[connId]?.tabs.some(
        (t) =>
          keyOf(t) === tabKey &&
          (t.kind === "sql" || t.kind === "mongo-console") &&
          t.agentOwner === connId,
      ) ?? false,
  );
}

/** The agent tab of spec 0029 (AC-12, AC-13) for one editor tab: takes the
 *  runs the assistant files for it, writes the statement in as the tab's
 *  text and runs it through the tab's own run path (`run`, handed a runner
 *  that reads through `ai_tab_run`), then answers with the columns, the
 *  first rows and the total. Your first edit makes it a normal editor tab,
 *  so the agent never writes over text you typed. */
export function useAgentTab({
  connId,
  tabKey,
  text,
  setText,
  run,
}: {
  connId: string;
  tabKey: string;
  text: string;
  setText: (text: string) => void;
  run: (request: AgentRunRequest, runner: AgentRunner) => void;
}): boolean {
  const isAgentTab = useIsAgentTab(connId, tabKey);
  // The text the agent last put in the tab; any other text is yours.
  const agentText = useRef<string | null>(null);
  useEffect(() => {
    if (!isAgentTab) {
      agentText.current = null;
      return;
    }
    if (agentText.current === null) agentText.current = text;
    else if (text !== agentText.current)
      useStudioStore.getState().setAgentOwner(connId, tabKey, null);
  }, [isAgentTab, text, connId, tabKey]);

  useEffect(
    () =>
      listenAgentRuns(tabKey, () => {
        const p = takeAgentRun(tabKey);
        if (!p) return;
        const { request, resolve } = p;
        agentText.current = request.statement;
        setText(request.statement);
        const runner: AgentRunner = async (runId, onChunk, database, schema) => {
          let columns: string[] = [];
          const rows: (string | null)[][] = [];
          let total = 0;
          const started = performance.now();
          try {
            const res = await aiTabRun({
              sessionId: request.sessionId,
              requestId: request.requestId,
              connId,
              database: request.database ?? database,
              schema: request.schema ?? schema,
              statement: request.statement,
              runId,
              onChunk: (chunk) => {
                if (chunk.columns) columns = chunk.columns;
                total += chunk.rows.length;
                rows.push(...chunk.rows.slice(0, AGENT_ROWS - rows.length));
                onChunk(chunk);
              },
            });
            resolve({
              columns: columns.length > 0 ? columns : res.columns,
              rows: rows.length > 0 ? rows : res.rows.slice(0, AGENT_ROWS),
              total: Math.max(total, res.rows.length),
              error: res.error ?? null,
              cancelled: !!res.cancelled,
              elapsed_ms: Math.round(performance.now() - started),
            });
            return res;
          } catch (e) {
            resolve(failed(e instanceof Error ? e.message : String(e)));
            throw e;
          }
        };
        run(request, runner);
      }),
    [tabKey, connId, setText, run],
  );
  return isAgentTab;
}
