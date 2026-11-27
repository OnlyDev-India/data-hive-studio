import { beforeEach, describe, expect, it } from "vitest";
import {
  applyAssistantEvent,
  emptyConversation,
  useAssistantStore,
  type Conversation,
} from "../assistant";

describe("applyAssistantEvent", () => {
  it("builds an assistant turn from steps, text and usage", () => {
    let c = emptyConversation();
    c = { ...c, working: true };
    c = applyAssistantEvent(c, {
      type: "step_started",
      call_id: "1",
      tool: "list_objects",
      statement: "list objects",
    });
    c = applyAssistantEvent(c, {
      type: "step_finished",
      call_id: "1",
      status: "ok",
      elapsed_ms: 12,
    });
    c = applyAssistantEvent(c, { type: "text_delta", text: "Here " });
    c = applyAssistantEvent(c, { type: "text_delta", text: "it is." });
    c = applyAssistantEvent(c, {
      type: "usage",
      input_tokens: 100,
      output_tokens: 20,
    });
    c = applyAssistantEvent(c, {
      type: "usage",
      input_tokens: 50,
      output_tokens: 5,
    });
    c = applyAssistantEvent(c, { type: "done", reason: "finished" });

    expect(c.turns).toHaveLength(1);
    expect(c.turns[0].text).toBe("Here it is.");
    expect(c.turns[0].steps[0]).toMatchObject({ status: "ok", elapsed_ms: 12 });
    expect(c.usage).toEqual({ input_tokens: 150, output_tokens: 25 });
    expect(c.working).toBe(false);
  });

  it("Stop marks running steps and notes it", () => {
    let c = applyAssistantEvent(emptyConversation(), {
      type: "step_started",
      call_id: "1",
      tool: "describe_object",
      statement: "describe users",
    });
    c = applyAssistantEvent(c, { type: "done", reason: "stopped" });
    expect(c.turns[0].steps[0].status).toBe("failed");
    expect(c.turns[0].error?.kind).toBe("stopped");
  });
});

describe("useAssistantStore", () => {
  beforeEach(() => {
    useAssistantStore.setState({
      conversations: {},
      editorSuggestion: {},
      panelOpen: {},
    });
  });

  it("hands an editor suggestion to its tab once", () => {
    const s = useAssistantStore.getState();
    s.applyEvent("sql:1", {
      type: "editor_suggestion",
      text: "select 1",
      note: "simple",
    });
    expect(
      useAssistantStore.getState().conversations["sql:1"].turns[0].suggestion,
    ).toBe("simple");
    expect(s.takeEditorSuggestion("sql:1")).toEqual({
      text: "select 1",
      note: "simple",
    });
    expect(
      useAssistantStore.getState().takeEditorSuggestion("sql:1"),
    ).toBeNull();
  });

  it("dropping a tab forgets its conversation and panel", () => {
    const s = useAssistantStore.getState();
    s.setPanelOpen("sql:2", true);
    s.pushTurn("sql:2", "user", "hi");
    s.dropTab("sql:2");
    const after = useAssistantStore.getState();
    expect(after.conversations["sql:2"]).toBeUndefined();
    expect(after.panelOpen["sql:2"]).toBeUndefined();
  });
});

describe("write cards", () => {
  function proposed() {
    let c = { ...emptyConversation(), working: true };
    c = applyAssistantEvent(c, {
      type: "write_proposed",
      call_id: "w1",
      statement: "UPDATE t SET a = 1",
      reason: "Fix the flag",
    });
    return c;
  }

  it("shows a pending card, then how it ended", () => {
    const c = proposed();
    const step = c.turns[0].steps[0];
    expect(step.tool).toBe("propose_write");
    expect(step.write).toEqual({ reason: "Fix the flag", state: "pending" });
    const ran = applyAssistantEvent(c, {
      type: "write_resolved",
      call_id: "w1",
      status: "ran",
      rows_affected: 3,
    });
    expect(ran.turns[0].steps[0].write?.state).toBe("ran");
    expect(ran.turns[0].steps[0].write?.rows_affected).toBe(3);
  });

  it("Stop cancels a pending card instead of failing it", () => {
    const stopped = applyAssistantEvent(proposed(), {
      type: "done",
      reason: "stopped",
    });
    expect(stopped.turns[0].steps[0].write?.state).toBe("stopped");
    expect(stopped.working).toBe(false);
  });
});

describe("installed agent events", () => {
  it("shows sign in until the agent is ready", () => {
    let c: Conversation = { ...emptyConversation(), session_id: "s", working: true };
    c = applyAssistantEvent(c, { type: "agent_state", state: "starting" });
    expect(c.agent?.state).toBe("starting");
    c = applyAssistantEvent(c, {
      type: "auth_required",
      methods: [],
      command: "codex login",
    });
    expect(c.agent).toEqual({
      state: "needs_auth",
      auth: { methods: [], command: "codex login" },
    });
    c = applyAssistantEvent(c, { type: "agent_state", state: "ready" });
    expect(c.agent).toEqual({ state: "ready", auth: undefined });
  });

  it("drops the session when the agent exits but keeps the conversation", () => {
    let c: Conversation = {
      ...emptyConversation(),
      session_id: "s",
      bound_to: "b",
      working: true,
    };
    c = applyAssistantEvent(c, { type: "text_delta", text: "partial" });
    c = applyAssistantEvent(c, {
      type: "error",
      kind: "agent_exited",
      message: "The agent stopped (exit code 1).",
      stderr_tail: "boom",
    });
    expect(c.session_id).toBeNull();
    expect(c.working).toBe(false);
    expect(c.turns[0].text).toBe("partial");
    expect(c.turns[0].error?.stderr_tail).toBe("boom");
  });

  it("keeps the session on an ordinary error", () => {
    let c: Conversation = { ...emptyConversation(), session_id: "s" };
    c = applyAssistantEvent(c, {
      type: "error",
      kind: "limit",
      message: "Stopped after 25 tool calls.",
    });
    expect(c.session_id).toBe("s");
  });
});

describe("agent chat from the session log (spec 0027)", () => {
  it("folds log items into turns, updating a tool step in place", () => {
    let c = emptyConversation();
    c = applyAssistantEvent(c, { type: "log_attached", agent_session_id: "a" });
    c = applyAssistantEvent(c, {
      type: "chat_item",
      item: { kind: "user", text: "how big is orders?" },
    });
    c = applyAssistantEvent(c, {
      type: "agent_status",
      busy: true,
      model: "claude-opus-5-5",
    });
    c = applyAssistantEvent(c, {
      type: "chat_item",
      item: {
        kind: "agent_tool",
        id: "t1",
        name: "Bash",
        summary: "ls",
        status: "running",
      },
    });
    c = applyAssistantEvent(c, {
      type: "chat_item",
      item: { kind: "reply", text: "Looking." },
    });
    c = applyAssistantEvent(c, {
      type: "chat_item",
      item: {
        kind: "agent_tool",
        id: "t1",
        name: "Bash",
        summary: "ls",
        status: "ok",
      },
    });
    c = applyAssistantEvent(c, {
      type: "chat_item",
      item: { kind: "reply", text: "About 2 GB." },
    });
    expect(c.term.log_attached).toBe(true);
    expect(c.term.model).toBe("claude-opus-5-5");
    expect(c.working).toBe(true);
    expect(c.turns.map((t) => t.role)).toEqual(["user", "assistant"]);
    const reply = c.turns[1];
    expect(reply.text).toBe("Looking.\n\nAbout 2 GB.");
    expect(reply.steps).toEqual([
      {
        call_id: "t1",
        tool: "Bash",
        statement: "ls",
        status: "ok",
        agent: true,
      },
    ]);

    c = applyAssistantEvent(c, { type: "agent_status", busy: false });
    expect(c.working).toBe(false);
    expect(c.term.model).toBe("claude-opus-5-5");
  });

  it("starts the chat over when the agent starts another conversation", () => {
    let c = emptyConversation();
    c = applyAssistantEvent(c, { type: "log_attached", agent_session_id: "a" });
    c = applyAssistantEvent(c, {
      type: "chat_item",
      item: { kind: "user", text: "hi" },
    });
    c = applyAssistantEvent(c, { type: "log_attached", agent_session_id: "a" });
    expect(c.turns).toHaveLength(1);
    c = applyAssistantEvent(c, { type: "log_attached", agent_session_id: "b" });
    expect(c.turns).toHaveLength(0);
    expect(c.term.agent_session_id).toBe("b");
  });

  it("shows and clears the waiting card, and an exit drops it", () => {
    let c = emptyConversation();
    c = applyAssistantEvent(c, {
      type: "waiting",
      kind: "permission",
      text: "Claude needs your permission to use Bash",
    });
    expect(c.term.waiting?.kind).toBe("permission");
    c = applyAssistantEvent(c, { type: "waiting_cleared" });
    expect(c.term.waiting).toBeNull();
    c = applyAssistantEvent(c, { type: "log_attached", agent_session_id: "a" });
    c = applyAssistantEvent(c, { type: "waiting", kind: "maybe", text: "x" });
    c = applyAssistantEvent(c, {
      type: "exited",
      code: 1,
      tail: "",
      can_resume: false,
    });
    expect(c.term.waiting).toBeNull();
    expect(c.term.log_attached).toBe(false);
  });
});
