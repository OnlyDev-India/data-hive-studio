import { describe, expect, it } from "vitest";
import type { AiEvent } from "@/shared/api/ai";
import {
  applyChatEvent,
  clampAssistantWidth,
  EMPTY_CHAT,
  useAssistantChat,
  type ChatState,
} from "../assistant-chat";

function run(state: ChatState, events: AiEvent[]): ChatState {
  return events.reduce(applyChatEvent, state);
}

describe("applyChatEvent", () => {
  it("streams one reply from its deltas and ends the turn", () => {
    const working: ChatState = {
      ...EMPTY_CHAT,
      sessionId: "s",
      status: "working",
    };
    const s = run(working, [
      { type: "message_start", id: "r1", at: 1 },
      { type: "text_delta", id: "r1", text: "Hel" },
      { type: "text_delta", id: "r1", text: "lo" },
      { type: "text_delta", text: "a per tab delta is ignored" },
      { type: "message_end", id: "r1" },
      { type: "turn_end", usage: { used: 10, window: 100 } },
    ]);
    expect(s.items).toEqual([
      { kind: "reply", id: "r1", text: "Hello", at: 1, done: true },
    ]);
    expect(s.status).toBe("ready");
    expect(s.usage).toEqual({ used: 10, window: 100 });
  });

  it("opens the composer once the agent is ready", () => {
    const s = applyChatEvent(
      { ...EMPTY_CHAT, status: "starting" },
      {
        type: "ready",
        models: [{ id: "sonnet", label: "Sonnet" }],
        supports: { interrupt: true, history: true, resume: true, usage: true },
      },
    );
    expect(s.status).toBe("ready");
    expect(s.models).toHaveLength(1);
  });

  it("shows app steps, blocked tools and notices as rows", () => {
    const s = run(EMPTY_CHAT, [
      {
        type: "app_step",
        id: "a1",
        action: "open_object",
        label: "Opened orders",
        target: { conn_id: "c1", tab: "table:orders" },
        ok: true,
        at: 2,
      },
      { type: "blocked", tool: "Bash" },
      { type: "notice", text: "Stopped." },
    ]);
    expect(s.items.map((i) => i.kind)).toEqual([
      "app_step",
      "blocked",
      "notice",
    ]);
  });

  it("keeps a tripwire stop through the exit that follows", () => {
    const s = run({ ...EMPTY_CHAT, status: "working" }, [
      { type: "message_start", id: "r", at: 1 },
      { type: "tripwire", tool: "Edit" },
      { type: "exited", code: 1, tail: "bye", can_resume: true },
    ]);
    expect(s.status).toBe("stopped");
    expect(s.items[0]).toMatchObject({ done: true });
    expect(s.exited).toEqual({ code: 1, tail: "bye", canResume: true });
  });
});

describe("clampAssistantWidth", () => {
  it("keeps the panel between 300 and 720 px", () => {
    expect(clampAssistantWidth(100)).toBe(300);
    expect(clampAssistantWidth(5000)).toBe(720);
    expect(clampAssistantWidth(412.6)).toBe(413);
    expect(clampAssistantWidth(Number.NaN)).toBe(400);
  });
});

describe("app wide chat: steps and cards (spec 0029)", () => {
  it("folds a database step, a write card and a connect card", () => {
    let s = EMPTY_CHAT;
    const evs: AiEvent[] = [
      {
        type: "step_started",
        call_id: "c1",
        tool: "run_read_query",
        statement: "select 1",
        conn_id: "pg",
        database: "shop",
      },
      { type: "step_finished", call_id: "c1", status: "ok", elapsed_ms: 4 },
      {
        type: "write_proposed",
        call_id: "w1",
        statement: "delete from t",
        reason: "clean",
        conn_id: "pg",
      },
      { type: "write_resolved", call_id: "w1", status: "rejected" },
      {
        type: "card",
        request_id: "r1",
        kind: "connect",
        payload: {
          name: "prod",
          engine: "PostgreSQL",
          label: "Production",
          reason: "x",
        },
      },
      { type: "card_cleared", request_id: "r1" },
    ];
    for (const ev of evs) s = applyChatEvent(s, ev);
    const [read, write, card] = s.items;
    expect(read.kind === "db_step" && read.step.status).toBe("ok");
    expect(read.kind === "db_step" && read.conn_id).toBe("pg");
    expect(write.kind === "db_step" && write.step.write?.state).toBe(
      "rejected",
    );
    expect(card.kind === "connect_card" && card.state).toBe("closed");
  });

  it("marks a setting step as undoable", () => {
    const s = applyChatEvent(EMPTY_CHAT, {
      type: "app_step",
      id: "s1",
      action: "set_setting",
      label: "Changed theme from light to dark",
      ok: true,
      at: 1,
      undo: true,
    });
    expect(s.items[0].kind === "app_step" && s.items[0].undo).toBe("available");
  });
});

describe("lifecycle and History (spec 0029 AC-28, AC-29, AC-35)", () => {
  const working: ChatState = {
    ...EMPTY_CHAT,
    sessionId: "s",
    status: "working",
  };

  it("a sign in error shows the card and the exit that follows keeps it", () => {
    const s = run(working, [
      { type: "agent_session", id: "a-1" },
      {
        type: "auth_required",
        methods: [],
        agent: "Claude Code",
        reason: "Claude Code is not signed in.",
        command: "claude, then /login",
      },
      { type: "exited", code: 1, tail: "Not logged in", can_resume: true },
    ]);
    expect(s.status).toBe("signing_in");
    expect(s.signIn?.command).toBe("claude, then /login");
    expect(s.agentSessionId).toBe("a-1");
    expect(s.exited?.code).toBe(1);
  });

  it("the per tab sign in buttons never reach the app wide chat", () => {
    const s = run(working, [
      { type: "auth_required", methods: [{ id: "x", name: "Login" }] },
    ]);
    expect(s.status).toBe("working");
  });

  it("a History pick draws its transcript without result rows", () => {
    const s = run({ ...EMPTY_CHAT, status: "starting" }, [
      {
        type: "history_loaded",
        items: [
          { kind: "user", text: "big tables?", at: 1 },
          { kind: "step", tool: "run_read_query", at: 2 },
          { kind: "reply", text: "orders.", at: 3 },
        ],
      },
    ]);
    expect(s.items.map((i) => i.kind)).toEqual(["user", "app_step", "reply"]);
    const step = s.items[1];
    expect(step.kind === "app_step" && step.label).toBe("Used run_read_query");
  });
});

describe("useAssistantChat", () => {
  it("Resume keeps the chat on screen, a new chat starts empty", () => {
    const store = useAssistantChat;
    store.setState({
      ...EMPTY_CHAT,
      items: [{ kind: "notice", id: "n", text: "hi" }],
      agentSessionId: "a-1",
      status: "exited",
    });
    store.getState().begin(null, true);
    expect(store.getState().items).toHaveLength(1);
    expect(store.getState().agentSessionId).toBe("a-1");
    expect(store.getState().status).toBe("starting");
    store.getState().begin(null);
    expect(store.getState().items).toHaveLength(0);
    expect(store.getState().agentSessionId).toBeNull();
  });

  it("editor requests wait for the panel and are taken once", () => {
    const store = useAssistantChat;
    store.getState().requestEditor({ text: "", mode: "fix", tab_id: "sql:1" });
    expect(store.getState().takeEditorRequests()).toHaveLength(1);
    expect(store.getState().takeEditorRequests()).toHaveLength(0);
  });
});
