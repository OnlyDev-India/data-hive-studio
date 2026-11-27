import { useEffect } from "react";
import {
  aiAgentAction,
  aiAgentCommands,
  aiAuthenticate,
  aiErrorCode,
  aiSend,
  aiSessionEnd,
  aiSessionStart,
  aiStop,
  type AiAgentAction,
  type AiAgentCommand,
  type AiMode,
} from "@/shared/api";
import type { EditorContext } from "@/shared/components/assistant-slot";
import {
  AGENT_GONE,
  EMPTY_TERM,
  emitPtyOutput,
  emptyConversation,
  useAssistantStore,
} from "@/shared/store/assistant";

/** Codes that mean the assistant needs setting up before it can answer. */
export const SETUP_CODES = new Set(["disabled", "provider_not_ready"]);
/** Codes where nothing was sent and the panel takes over: setup, or the
 *  connection's AI access is Off. */
const HELD_CODES = new Set([...SETUP_CODES, "access_off"]);

const MESSAGES: Record<string, string> = {
  connection_lost: "The connection is closed. Reconnect, then ask again.",
  busy: "Still working on the last request.",
  agent_not_found:
    "The agent wasn't found or couldn't start. Check its path in Settings → AI.",
  agent_exited: "The agent has stopped. Ask again to start it fresh.",
  pty_failed: "The agent's terminal couldn't start. Try again.",
  store_newer_version:
    "Saved keys were made by a newer version of DH Studio. Update the app to use them.",
};

function endQuietly(sessionId: string | null) {
  if (sessionId) void aiSessionEnd(sessionId).catch(() => {});
}

/** What an editor action hears while the agent is mid task (AC-11). */
export const AGENT_BUSY_MESSAGE =
  "The agent is working, try again when it's done.";

/** The message for a session start or send error code. */
export function assistantErrorMessage(code: string, e?: unknown): string {
  return MESSAGES[code] ?? (e instanceof Error ? e.message : String(e ?? code));
}

/** Tabs whose agent terminal is starting, so a view that mounts twice
 *  starts one CLI. */
const startingAgents = new Set<string>();

/** One editor tab's conversation: starts the Rust session on the first send
 *  (nothing is sent before), keeps it bound to the tab's connection and
 *  database, and ends it when the tab closes (AC-20). */
export function useAssistantSession({
  tabKey,
  connId,
  database,
  schema,
}: {
  tabKey: string;
  connId: string;
  database?: string;
  schema?: string;
}) {
  const conversation =
    useAssistantStore((s) => s.conversations[tabKey]) ?? emptyConversation();
  const bound = [connId, database ?? "", schema ?? ""].join("\u0000");

  // Switching the tab's database starts a new session on the next send; the
  // old conversation stays visible.
  useEffect(() => {
    const store = useAssistantStore.getState();
    const c = store.conversations[tabKey];
    if (!c?.session_id || c.bound_to === bound) return;
    endQuietly(c.session_id);
    store.patchConversation(tabKey, (prev) => ({
      ...prev,
      session_id: null,
      bound_to: null,
      working: false,
    }));
    store.pushTurn(
      tabKey,
      "note",
      `Now on ${database ?? "the connection's own database"}. The next question starts fresh.`,
    );
  }, [bound, tabKey, database]);

  // The panel unmounts with its editor tab: end the session and forget it.
  useEffect(
    () => () => {
      const store = useAssistantStore.getState();
      endQuietly(store.conversations[tabKey]?.session_id ?? null);
      store.dropTab(tabKey);
    },
    [tabKey],
  );

  /** Sends a request. Returns an error code the panel handles (setup), or
   *  null once the request is on its way. */
  async function send(
    text: string,
    mode: AiMode,
    ctx: EditorContext,
  ): Promise<string | null> {
    const store = useAssistantStore.getState();
    store.pushTurn(tabKey, "user", text);
    store.patchConversation(tabKey, (c) => ({ ...c, working: true }));
    const request = {
      mode,
      text,
      editor_text: ctx.text,
      selection: ctx.selection || undefined,
    };
    const start = async () => {
      let id: string | null = null;
      id = await aiSessionStart({
        connId,
        database,
        schema,
        providerId: store.conversations[tabKey]?.provider_id ?? undefined,
        sourceTabId: tabKey,
        onEvent: (ev) => {
          if (ev.type === "pty_output") return emitPtyOutput(tabKey, ev.data);
          useAssistantStore.getState().applyEvent(tabKey, ev);
          // The agent process is gone: end its session in Rust too. The
          // next question starts a new one.
          if (ev.type === "error" && AGENT_GONE.has(ev.kind)) endQuietly(id);
        },
      });
      store.patchConversation(tabKey, (c) => ({
        ...c,
        session_id: id,
        bound_to: bound,
      }));
      return id;
    };

    try {
      let id = store.conversations[tabKey]?.session_id ?? null;
      id ??= await start();
      try {
        await aiSend(id, request);
      } catch (e) {
        // The session ended under us (assistant turned off and on again):
        // start a fresh one once.
        if (aiErrorCode(e) !== "session_ended") throw e;
        await aiSend(await start(), request);
      }
      return null;
    } catch (e) {
      const code = aiErrorCode(e);
      store.patchConversation(tabKey, (c) => ({ ...c, working: false }));
      if (HELD_CODES.has(code)) {
        // Nothing was sent: take the question back out, the panel keeps it
        // in the composer for after setup.
        store.patchConversation(tabKey, (c) => ({
          ...c,
          turns: c.turns.slice(0, -1),
        }));
        return code;
      }
      store.patchConversation(tabKey, (c) => ({
        ...c,
        turns: [
          ...c.turns,
          {
            id: Date.now(),
            role: "assistant",
            text: "",
            steps: [],
            error: {
              kind: code,
              message:
                MESSAGES[code] ?? (e instanceof Error ? e.message : String(e)),
            },
          },
        ],
      }));
      return code;
    }
  }

  /** Starts an installed agent's CLI in a terminal of `cols` by `rows`
   *  (spec 0027): the terminal view calls this when it mounts with no live
   *  session. Returns an error code, or null once it runs. */
  async function startAgent(
    cols: number,
    rows: number,
  ): Promise<string | null> {
    const store = useAssistantStore.getState();
    if (store.conversations[tabKey]?.session_id || startingAgents.has(tabKey))
      return null;
    startingAgents.add(tabKey);
    // A new CLI: its log, status and waiting card start over. The view
    // picked in this panel stays.
    store.patchConversation(tabKey, (c) => ({
      ...c,
      exited: null,
      working: false,
      term: { ...EMPTY_TERM, view: c.term.view },
    }));
    let id: string | null = null;
    try {
      id = await aiSessionStart({
        connId,
        database,
        schema,
        providerId: store.conversations[tabKey]?.provider_id ?? undefined,
        sourceTabId: tabKey,
        cols,
        rows,
        onEvent: (ev) => {
          if (ev.type === "pty_output") return emitPtyOutput(tabKey, ev.data);
          useAssistantStore.getState().applyEvent(tabKey, ev);
          // The CLI exited: end its session in Rust (the MCP server and the
          // token on disk go with it). A new start makes a new one.
          if (ev.type === "exited") endQuietly(id);
        },
      });
      store.patchConversation(tabKey, (c) => ({
        ...c,
        session_id: id,
        bound_to: bound,
      }));
      return null;
    } catch (e) {
      return aiErrorCode(e);
    } finally {
      startingAgents.delete(tabKey);
    }
  }

  /** Pastes into the running CLI (spec 0027): the composer's text as is,
   *  or an editor action's prepared prompt, refused with `busy` while the
   *  agent is mid task. The prompt shows in the chat from the agent's log.
   *  Returns an error code, or null once it's typed. */
  async function sendToAgent(
    text: string,
    mode: AiMode,
    ctx?: EditorContext,
  ): Promise<string | null> {
    const id = useAssistantStore.getState().conversations[tabKey]?.session_id;
    if (!id) return "session_ended";
    try {
      await aiSend(id, {
        mode,
        text,
        editor_text: ctx?.text,
        selection: ctx?.selection || undefined,
      });
      return null;
    } catch (e) {
      return aiErrorCode(e);
    }
  }

  /** A header, slash menu or waiting card action. Resolves to whether it
   *  opened one of the CLI's own screens, or an error code. */
  async function agentAction(
    action: AiAgentAction,
  ): Promise<{ opens_screen: boolean } | { error: string }> {
    const id = useAssistantStore.getState().conversations[tabKey]?.session_id;
    if (!id) return { error: "session_ended" };
    try {
      return await aiAgentAction(id, action);
    } catch (e) {
      return { error: aiErrorCode(e) };
    }
  }

  async function agentCommands(): Promise<AiAgentCommand[]> {
    const id = useAssistantStore.getState().conversations[tabKey]?.session_id;
    if (!id) return [];
    return aiAgentCommands(id).catch(() => []);
  }

  /** Shows the chat or the terminal in this panel. */
  function setView(view: "chat" | "terminal") {
    useAssistantStore.getState().patchConversation(tabKey, (c) => ({
      ...c,
      term: { ...c.term, view },
    }));
  }

  function stop() {
    const id = useAssistantStore.getState().conversations[tabKey]?.session_id;
    if (id) void aiStop(id).catch(() => {});
  }

  /** Signs the agent in with `methodId`, or tries again without one. */
  async function authenticate(methodId?: string): Promise<string | null> {
    const id = useAssistantStore.getState().conversations[tabKey]?.session_id;
    if (!id) return "session_ended";
    try {
      await aiAuthenticate(id, methodId);
      return null;
    } catch (e) {
      return aiErrorCode(e);
    }
  }

  /** Picks another provider for this tab. A provider never continues
   *  another's conversation, so this starts a fresh one (AC-5). */
  function switchProvider(providerId: string, label: string) {
    const store = useAssistantStore.getState();
    endQuietly(store.conversations[tabKey]?.session_id ?? null);
    store.patchConversation(tabKey, () => ({
      ...emptyConversation(),
      provider_id: providerId,
    }));
    store.pushTurn(
      tabKey,
      "note",
      `Now answering with ${label}. This is a fresh conversation.`,
    );
  }

  function clear() {
    const store = useAssistantStore.getState();
    endQuietly(store.conversations[tabKey]?.session_id ?? null);
    const provider_id = store.conversations[tabKey]?.provider_id ?? null;
    store.clearConversation(tabKey);
    store.patchConversation(tabKey, (c) => ({ ...c, provider_id }));
  }

  return {
    conversation,
    send,
    startAgent,
    sendToAgent,
    agentAction,
    agentCommands,
    setView,
    stop,
    clear,
    authenticate,
    switchProvider,
  };
}
