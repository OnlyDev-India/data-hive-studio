// Runs the app wide assistant asks of an agent tab (spec 0029 AC-12), by
// tab key. The assistant feature files a request; the editor tab, which owns
// the text, the result grid and the run path, takes it and answers it.
// Every editor tab of an open connection stays mounted, so a tab in the
// background still takes its request.

export interface AgentRunRequest {
  sessionId: string;
  requestId: string;
  statement: string;
  /** The database (MongoDB: the console's) to run on; null keeps the tab's. */
  database: string | null;
  schema: string | null;
}

/** What the tab saw: the columns, the first rows, and the total. Rust caps
 *  what the agent gets from it. */
export interface AgentRunOutcome {
  columns: string[];
  rows: (string | null)[][];
  total: number;
  error: string | null;
  cancelled: boolean;
  elapsed_ms: number;
}

/** Rows the tab keeps for the answer: Rust sends the agent at most 50. */
export const AGENT_ROWS = 50;

interface Pending {
  request: AgentRunRequest;
  resolve: (outcome: AgentRunOutcome) => void;
}

const pending = new Map<string, Pending>();
const listeners = new Map<string, () => void>();

/** Files a run for the tab `tabKey` and waits for its outcome. A request
 *  still waiting for that tab is answered as replaced. */
export function requestAgentRun(
  tabKey: string,
  request: AgentRunRequest,
): Promise<AgentRunOutcome> {
  pending.get(tabKey)?.resolve(failed("Replaced by a newer run."));
  return new Promise((resolve) => {
    pending.set(tabKey, { request, resolve });
    listeners.get(tabKey)?.();
  });
}

/** The tab `tabKey` hears of its requests through `notify`, right away if
 *  one is already waiting. Returns the function that stops listening. */
export function listenAgentRuns(tabKey: string, notify: () => void) {
  listeners.set(tabKey, notify);
  if (pending.has(tabKey)) notify();
  return () => {
    if (listeners.get(tabKey) === notify) listeners.delete(tabKey);
  };
}

export function takeAgentRun(tabKey: string): Pending | undefined {
  const p = pending.get(tabKey);
  pending.delete(tabKey);
  return p;
}

export function failed(error: string): AgentRunOutcome {
  return {
    columns: [],
    rows: [],
    total: 0,
    error,
    cancelled: false,
    elapsed_ms: 0,
  };
}
