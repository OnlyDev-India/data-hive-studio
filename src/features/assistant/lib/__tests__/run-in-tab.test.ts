import { beforeEach, describe, expect, it } from "vitest";
import { useStudioStore } from "@/shared/store";
import { useAssistantChat } from "@/shared/store/assistant-chat";
import { tabKey } from "@/shared/store/tab-utils";
import {
  takeAgentRun,
  type AgentRunOutcome,
} from "@/shared/components/query-editor/agent-runs";
import type { ConnectionInfo } from "@/shared/api/types";
import { runAppAction } from "../app-actions";
import { markTyped } from "../focus-guard";

const CTX = { sessionId: "s1", requestId: "r1" };
const OUTCOME: AgentRunOutcome = {
  columns: ["id"],
  rows: [["1"]],
  total: 1,
  error: null,
  cancelled: false,
  elapsed_ms: 3,
};

function agentTabs() {
  return (useStudioStore.getState().workspaces.c1?.tabs ?? []).filter(
    (t) => t.kind === "sql" && t.agentOwner === "c1",
  );
}

/** Runs `statement` and answers the run the way the mounted tab would. */
async function run(statement: string) {
  const pending = runAppAction(
    "run_in_tab",
    { conn_id: "c1", mongo: false, database: null, schema: null, statement },
    CTX,
  );
  const [tab] = agentTabs();
  const filed = tab && takeAgentRun(tabKey(tab));
  expect(filed?.request.statement).toBe(statement);
  filed?.resolve(OUTCOME);
  return pending;
}

beforeEach(() => {
  markTyped(0);
  useAssistantChat.setState({ follow: true });
  useStudioStore.setState({
    open: [{ id: "c1", name: "shop", kind: "postgres" } as ConnectionInfo],
    activeId: "c1",
    workspaces: {},
    sqlSeeds: {},
  });
});

describe("run_in_tab", () => {
  it("creates one agent tab with the statement and answers with the run", async () => {
    const answer = await run("SELECT 1");
    const tabs = agentTabs();
    expect(tabs).toHaveLength(1);
    const key = tabKey(tabs[0]);
    expect(useStudioStore.getState().sqlSeeds[key]).toBe("SELECT 1");
    expect(answer).toMatchObject({
      ok: true,
      result: { tab: key, background: false, columns: ["id"], total: 1 },
    });
  });

  it("reuses the agent tab on the next run", async () => {
    await run("SELECT 1");
    await run("SELECT 2");
    expect(agentTabs()).toHaveLength(1);
  });

  it("opens a new agent tab once you typed in the old one, leaving your text", async () => {
    await run("SELECT 1");
    const [old] = agentTabs();
    const oldKey = tabKey(old);
    useStudioStore.getState().updateSqlSeed(oldKey, "SELECT mine");
    useStudioStore.getState().setAgentOwner("c1", oldKey, null);
    await run("SELECT 2");
    const [now] = agentTabs();
    expect(tabKey(now)).not.toBe(oldKey);
    expect(useStudioStore.getState().sqlSeeds[oldKey]).toBe("SELECT mine");
  });

  it("leaves your view alone while you are typing", async () => {
    await run("SELECT 1");
    useStudioStore.getState().openSql("c1", "SELECT yours");
    const yours = useStudioStore.getState().workspaces.c1?.active;
    markTyped();
    const answer = await run("SELECT 2");
    expect(answer).toMatchObject({ ok: true, result: { background: true } });
    expect(useStudioStore.getState().workspaces.c1?.active).toEqual(yours);
  });

  it("refuses without a chat to run it for", async () => {
    const answer = await runAppAction("run_in_tab", {
      conn_id: "c1",
      mongo: false,
      database: null,
      schema: null,
      statement: "SELECT 1",
    });
    expect(answer.ok).toBe(false);
    expect(agentTabs()).toHaveLength(0);
  });
});
