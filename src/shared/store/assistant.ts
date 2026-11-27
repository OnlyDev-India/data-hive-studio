import { create } from "zustand";
import type {
  AiAgentProfile,
  AiAgentState,
  AiAgentView,
  AiAuthMethod,
  AiChatItem,
  AiEvent,
  AiStepStatus,
  AiWaitingKind,
  AiWriteStatus,
} from "@/shared/api";

// The AI assistant's conversations (spec 0026), one per editor tab, keyed by
// tab key. Its own store and never persisted: conversations live only while
// the app runs (AC-21). The query editor never imports the assistant
// feature; it talks through here (`editorSuggestion`, `panelOpen`).

/** A `propose_write` card (AC-11). `running` once you pressed Run and the
 *  gate passed, until Rust says how it went. */
export interface AssistantWrite {
  reason: string;
  state: "pending" | "running" | AiWriteStatus;
  rows_affected?: number;
  error?: string;
}

export interface AssistantStep {
  call_id: string;
  tool: string;
  statement: string;
  status: "running" | AiStepStatus;
  elapsed_ms?: number;
  preview?: unknown;
  /** Set on a write card, which shows in the steps where it was asked. */
  write?: AssistantWrite;
  /** One of an installed agent's own tools, from its log (spec 0027):
   *  `statement` holds its short input. */
  agent?: boolean;
}

export interface AssistantTurn {
  id: number;
  role: "user" | "assistant" | "note";
  text: string;
  steps: AssistantStep[];
  /** The assistant proposed editor text in this turn (its note). */
  suggestion?: string;
  error?: { kind: string; message: string; stderr_tail?: string };
}

/** An installed agent's state (AC-17): `auth` while it waits for sign in. */
export interface AgentStatus {
  state: AiAgentState;
  auth?: { methods: AiAuthMethod[]; command?: string };
}

/** Errors after which the agent process is gone: the next question starts
 *  a new session, and the old conversation stays visible. */
export const AGENT_GONE = new Set([
  "agent_exited",
  "agent_failed",
  "agent_unsupported",
]);

/** A running installed agent beyond its screen (spec 0027). */
export interface AgentTerm {
  profile: AiAgentProfile | null;
  /** The agent's own conversation id, once its log was found. */
  agent_session_id: string | null;
  log_attached: boolean;
  /** The view picked in this panel; null follows the remembered one. */
  view: AiAgentView | null;
  busy: boolean;
  waiting: { kind: AiWaitingKind; text: string } | null;
  model: string | null;
  mode: string | null;
}

export const EMPTY_TERM: AgentTerm = {
  profile: null,
  agent_session_id: null,
  log_attached: false,
  view: null,
  busy: false,
  waiting: null,
  model: null,
  mode: null,
};

export interface Conversation {
  session_id: string | null;
  /** The connection and database the live session is bound to. */
  bound_to: string | null;
  turns: AssistantTurn[];
  working: boolean;
  usage: { input_tokens: number; output_tokens: number } | null;
  /** Set on a session with an installed agent. */
  agent: AgentStatus | null;
  /** The provider picked in this tab's panel; null means the default. */
  provider_id: string | null;
  /** An installed agent's CLI exited on its own (spec 0027). */
  exited: { code: number | null; tail: string } | null;
  term: AgentTerm;
}

export interface EditorSuggestion {
  text: string;
  note: string;
}

const EMPTY: Conversation = {
  session_id: null,
  bound_to: null,
  turns: [],
  working: false,
  usage: null,
  agent: null,
  provider_id: null,
  exited: null,
  term: EMPTY_TERM,
};

// Terminal output skips the store: it arrives every 16 ms while an agent
// draws, and only the mounted terminal view needs it.
type PtyListener = (bytes: Uint8Array) => void;
const ptyListeners = new Map<string, Set<PtyListener>>();

/** Hands `tabKey`'s terminal output to `fn` until the returned call. */
export function onPtyOutput(tabKey: string, fn: PtyListener): () => void {
  let set = ptyListeners.get(tabKey);
  if (!set) {
    set = new Set();
    ptyListeners.set(tabKey, set);
  }
  set.add(fn);
  return () => {
    set.delete(fn);
    if (set.size === 0) ptyListeners.delete(tabKey);
  };
}

export function decodeBase64(data: string): Uint8Array {
  const bin = atob(data);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

export function emitPtyOutput(tabKey: string, data: string) {
  const set = ptyListeners.get(tabKey);
  if (!set) return;
  const bytes = decodeBase64(data);
  for (const fn of set) fn(bytes);
}

let turn_seq = 0;

function lastAssistant(conv: Conversation): Conversation {
  const last = conv.turns[conv.turns.length - 1];
  if (last?.role === "assistant") return conv;
  return {
    ...conv,
    turns: [
      ...conv.turns,
      { id: ++turn_seq, role: "assistant", text: "", steps: [] },
    ],
  };
}

function patchLast(
  conv: Conversation,
  patch: (t: AssistantTurn) => AssistantTurn,
): Conversation {
  const c = lastAssistant(conv);
  const turns = c.turns.slice();
  turns[turns.length - 1] = patch(turns[turns.length - 1]);
  return { ...c, turns };
}

/** Updates the write card `call_id`, in whichever turn holds it. */
export function patchWrite(
  conv: Conversation,
  call_id: string,
  patch: (w: AssistantWrite) => AssistantWrite,
): Conversation {
  return {
    ...conv,
    turns: conv.turns.map((t) =>
      t.steps.some((s) => s.call_id === call_id && s.write)
        ? {
            ...t,
            steps: t.steps.map((s) =>
              s.call_id === call_id && s.write
                ? { ...s, write: patch(s.write) }
                : s,
            ),
          }
        : t,
    ),
  };
}

const TOOL_STATUS = { running: "running", ok: "ok", failed: "failed" } as const;

/** Folds one chat item from the agent's log into the turns: the same
 *  turns the API key path draws, so the chat view reuses its rendering. */
function applyChatItem(conv: Conversation, item: AiChatItem): Conversation {
  switch (item.kind) {
    case "user":
      return {
        ...conv,
        turns: [
          ...conv.turns,
          { id: ++turn_seq, role: "user", text: item.text, steps: [] },
        ],
      };
    case "notice":
      return {
        ...conv,
        turns: [
          ...conv.turns,
          { id: ++turn_seq, role: "note", text: item.text, steps: [] },
        ],
      };
    case "reply":
      return patchLast(conv, (t) => ({
        ...t,
        text: t.text ? `${t.text}\n\n${item.text}` : item.text,
      }));
    case "agent_tool": {
      const status = TOOL_STATUS[item.status];
      const seen = conv.turns.some((t) =>
        t.steps.some((s) => s.agent && s.call_id === item.id),
      );
      if (seen)
        return {
          ...conv,
          turns: conv.turns.map((t) => ({
            ...t,
            steps: t.steps.map((s) =>
              s.agent && s.call_id === item.id ? { ...s, status } : s,
            ),
          })),
        };
      return patchLast(conv, (t) => ({
        ...t,
        steps: [
          ...t.steps,
          {
            call_id: item.id,
            tool: item.name,
            statement: item.summary,
            status,
            agent: true,
          },
        ],
      }));
    }
  }
}

function patchTerm(
  conv: Conversation,
  patch: Partial<AgentTerm>,
): Conversation {
  return { ...conv, term: { ...conv.term, ...patch } };
}

/** Folds one session event into the conversation. Pure, for tests. */
export function applyAssistantEvent(
  conv: Conversation,
  ev: AiEvent,
): Conversation {
  switch (ev.type) {
    case "text_delta":
      return patchLast(conv, (t) => ({ ...t, text: t.text + ev.text }));
    case "step_started":
      return patchLast(conv, (t) => ({
        ...t,
        steps: [
          ...t.steps,
          {
            call_id: ev.call_id,
            tool: ev.tool,
            statement: ev.statement,
            status: "running",
          },
        ],
      }));
    case "step_finished":
      return patchLast(conv, (t) => ({
        ...t,
        steps: t.steps.map((s) =>
          s.call_id === ev.call_id
            ? {
                ...s,
                status: ev.status,
                elapsed_ms: ev.elapsed_ms,
                preview: ev.preview,
              }
            : s,
        ),
      }));
    case "write_proposed":
      return patchLast(conv, (t) => ({
        ...t,
        steps: [
          ...t.steps,
          {
            call_id: ev.call_id,
            tool: "propose_write",
            statement: ev.statement,
            status: "running",
            write: { reason: ev.reason, state: "pending" },
          },
        ],
      }));
    case "write_resolved":
      return patchWrite(conv, ev.call_id, (w) => ({
        ...w,
        state: ev.status,
        rows_affected: ev.rows_affected,
        error: ev.error,
      }));
    case "editor_suggestion":
      return patchLast(conv, (t) => ({
        ...t,
        suggestion: ev.note || "Proposed a change",
      }));
    case "usage":
      return {
        ...conv,
        usage: {
          input_tokens: (conv.usage?.input_tokens ?? 0) + ev.input_tokens,
          output_tokens: (conv.usage?.output_tokens ?? 0) + ev.output_tokens,
        },
      };
    case "error": {
      const next = patchLast(conv, (t) => ({
        ...t,
        error: {
          kind: ev.kind,
          message: ev.message,
          stderr_tail: ev.stderr_tail,
        },
      }));
      return AGENT_GONE.has(ev.kind)
        ? {
            ...next,
            session_id: null,
            bound_to: null,
            agent: null,
            working: false,
          }
        : next;
    }
    case "agent_state":
      return {
        ...conv,
        agent: {
          state: ev.state,
          auth: ev.state === "ready" ? undefined : conv.agent?.auth,
        },
      };
    case "auth_required":
      return {
        ...conv,
        agent: {
          state: "needs_auth",
          auth: { methods: ev.methods, command: ev.command },
        },
      };
    case "pty_output":
      return conv;
    case "exited":
      return {
        ...conv,
        session_id: null,
        bound_to: null,
        working: false,
        exited: { code: ev.code, tail: ev.tail },
        term: { ...conv.term, busy: false, waiting: null, log_attached: false },
      };
    case "agent_profile":
      return patchTerm(conv, { profile: ev.profile });
    case "log_attached": {
      // Another conversation in the same CLI (`/clear`, `/resume`): its
      // log is read from the top, so the chat starts over.
      const prev = conv.term.agent_session_id;
      const fresh =
        prev && prev !== ev.agent_session_id ? { ...conv, turns: [] } : conv;
      return patchTerm(fresh, {
        log_attached: true,
        agent_session_id: ev.agent_session_id,
      });
    }
    case "chat_item":
      return applyChatItem(conv, ev.item);
    case "agent_status":
      return {
        ...patchTerm(conv, {
          busy: ev.busy,
          ...(ev.model ? { model: ev.model } : {}),
          ...(ev.mode ? { mode: ev.mode } : {}),
        }),
        working: ev.busy,
      };
    case "waiting":
      return patchTerm(conv, { waiting: { kind: ev.kind, text: ev.text } });
    case "waiting_cleared":
      return patchTerm(conv, { waiting: null });
    case "done":
      return {
        ...(ev.reason === "stopped"
          ? patchLast(conv, (t) => ({
              ...t,
              steps: t.steps.map((s) =>
                s.write
                  ? s.write.state === "pending" || s.write.state === "running"
                    ? { ...s, write: { ...s.write, state: "stopped" as const } }
                    : s
                  : s.status === "running"
                    ? { ...s, status: "failed" as const }
                    : s,
              ),
              error: t.error ?? { kind: "stopped", message: "Stopped." },
            }))
          : conv),
        working: false,
      };
    // The app wide chat's events (spec 0029) never reach a per tab panel.
    default:
      return conv;
  }
}

interface AssistantStore {
  panelOpen: Record<string, boolean>;
  togglePanel: (tabKey: string) => void;
  setPanelOpen: (tabKey: string, open: boolean) => void;
  conversations: Record<string, Conversation>;
  patchConversation: (
    tabKey: string,
    patch: (c: Conversation) => Conversation,
  ) => void;
  applyEvent: (tabKey: string, ev: AiEvent) => void;
  pushTurn: (tabKey: string, role: "user" | "note", text: string) => void;
  clearConversation: (tabKey: string) => void;
  /** Proposed editor text waiting for its tab's editor to pick it up. */
  editorSuggestion: Record<string, EditorSuggestion>;
  /** Hands proposed text to `tabKey`'s editor (the app wide chat). */
  suggestEditorText: (tabKey: string, s: EditorSuggestion) => void;
  takeEditorSuggestion: (tabKey: string) => EditorSuggestion | null;
  /** Drops everything for a closed tab. */
  dropTab: (tabKey: string) => void;
}

function without<T>(map: Record<string, T>, key: string): Record<string, T> {
  if (!(key in map)) return map;
  const next = { ...map };
  delete next[key];
  return next;
}

export const useAssistantStore = create<AssistantStore>()((set, get) => ({
  panelOpen: {},
  togglePanel: (tabKey) =>
    set((s) => ({
      panelOpen: { ...s.panelOpen, [tabKey]: !s.panelOpen[tabKey] },
    })),
  setPanelOpen: (tabKey, open) =>
    set((s) => ({ panelOpen: { ...s.panelOpen, [tabKey]: open } })),

  conversations: {},
  patchConversation: (tabKey, patch) =>
    set((s) => ({
      conversations: {
        ...s.conversations,
        [tabKey]: patch(s.conversations[tabKey] ?? EMPTY),
      },
    })),
  applyEvent: (tabKey, ev) => {
    get().patchConversation(tabKey, (c) => applyAssistantEvent(c, ev));
    if (ev.type === "editor_suggestion") {
      set((s) => ({
        editorSuggestion: {
          ...s.editorSuggestion,
          [tabKey]: { text: ev.text, note: ev.note },
        },
      }));
    }
  },
  pushTurn: (tabKey, role, text) =>
    get().patchConversation(tabKey, (c) => ({
      ...c,
      turns: [...c.turns, { id: ++turn_seq, role, text, steps: [] }],
    })),
  clearConversation: (tabKey) => get().patchConversation(tabKey, () => EMPTY),

  editorSuggestion: {},
  suggestEditorText: (tabKey, suggestion) =>
    set((s) => ({
      editorSuggestion: { ...s.editorSuggestion, [tabKey]: suggestion },
    })),
  takeEditorSuggestion: (tabKey) => {
    const s = get().editorSuggestion[tabKey] ?? null;
    if (s)
      set((st) => ({ editorSuggestion: without(st.editorSuggestion, tabKey) }));
    return s;
  },

  dropTab: (tabKey) =>
    set((s) => ({
      panelOpen: without(s.panelOpen, tabKey),
      conversations: without(s.conversations, tabKey),
      editorSuggestion: without(s.editorSuggestion, tabKey),
    })),
}));

export function emptyConversation(): Conversation {
  return EMPTY;
}
