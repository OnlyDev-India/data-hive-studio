// The app wide assistant chat (spec 0029): one conversation for the whole
// app, drawn in the docked right panel. Only in memory; Rust owns the
// session and sends every change as an `AiEvent`, folded in here by
// `applyChatEvent`.
import { create } from "zustand";
import type {
  AiChip,
  AiConnectCard,
  AiChatUsage,
  AiEvent,
  AiHistoryItem,
  AiModel,
  AiOutgoing,
  AiQueued,
  AiSupports,
} from "@/shared/api/ai";
import type { AssistantStep, AssistantWrite } from "./assistant";

/** The panel's width range and default, in px (AC-1). */
export const ASSISTANT_WIDTH = { min: 300, max: 720, default: 400 } as const;

export function clampAssistantWidth(px: number): number {
  if (!Number.isFinite(px)) return ASSISTANT_WIDTH.default;
  return Math.round(
    Math.min(ASSISTANT_WIDTH.max, Math.max(ASSISTANT_WIDTH.min, px)),
  );
}

export type ChatItem =
  /** Your message. `label` and `detail` show an editor action folded
   *  ("Fix with AI" with its statement). */
  | {
      kind: "user";
      id: string;
      text: string;
      at: number;
      label?: string;
      detail?: string;
      chips?: string[];
    }
  /** The agent's thinking (AC-21): open until `done`, then "Thought for
   *  N s". */
  | {
      kind: "thinking";
      id: string;
      at: number;
      done: boolean;
      durationMs?: number;
      text?: string;
    }
  | { kind: "reply"; id: string; text: string; at: number; done: boolean }
  | {
      kind: "app_step";
      id: string;
      label: string;
      target?: { conn_id: string; tab: string | null };
      ok: boolean;
      at: number;
      /** `available` until Undo was used (`done`). */
      undo?: "available" | "running" | "done";
    }
  /** A connect card (AC-17). `open` until answered or cleared. */
  | {
      kind: "connect_card";
      id: string;
      card: AiConnectCard;
      state: "open" | "connecting" | "closed";
    }
  /** A database tool call (0026 steps): `id` is its call id. A write card
   *  is a step with `write` set. */
  | {
      kind: "db_step";
      id: string;
      step: AssistantStep;
      conn_id: string | null;
      database: string | null;
    }
  | { kind: "blocked"; id: string; tool: string }
  | { kind: "notice"; id: string; text: string };

export type DbStepItem = Extract<ChatItem, { kind: "db_step" }>;

/** `none`: no session yet. `starting`: the agent is coming up.
 *  `signing_in`: it needs you to sign it in (AC-28). `ready`: it takes
 *  messages. `working`: a turn runs. `exited`: the process ended on its
 *  own. `stopped`: the tripwire ended it (New chat only). */
export type ChatStatus =
  | "none"
  | "starting"
  | "signing_in"
  | "ready"
  | "working"
  | "exited"
  | "stopped";

/** The sign in card (AC-28): the command to run in your own terminal. */
export interface SignInCard {
  agent: string;
  reason: string;
  command: string;
}

export interface ChatState {
  sessionId: string | null;
  status: ChatStatus;
  items: ChatItem[];
  models: AiModel[];
  currentModel: string | null;
  supports: AiSupports | null;
  usage: AiChatUsage | null;
  /** Messages waiting for the turn to end, mirrored from Rust (AC-26). */
  queue: AiQueued[];
  queuePaused: boolean;
  exited: { code: number | null; tail: string; canResume: boolean } | null;
  signIn: SignInCard | null;
  /** The agent's own id for this chat, which Resume and Retry continue. */
  agentSessionId: string | null;
  /** Why the session could not start, as a short message. */
  error: string | null;
}

export const EMPTY_CHAT: ChatState = {
  sessionId: null,
  status: "none",
  items: [],
  models: [],
  currentModel: null,
  supports: null,
  usage: null,
  queue: [],
  queuePaused: false,
  exited: null,
  signIn: null,
  agentSessionId: null,
  error: null,
};

let seq = 0;
function localId(prefix: string): string {
  seq += 1;
  return `${prefix}-${seq}`;
}

function patchReply(
  items: ChatItem[],
  id: string,
  patch: (r: Extract<ChatItem, { kind: "reply" }>) => ChatItem,
): ChatItem[] {
  // The reply being patched is almost always the last item.
  for (let i = items.length - 1; i >= 0; i--) {
    const it = items[i];
    if (it.kind === "reply" && it.id === id) {
      const next = items.slice();
      next[i] = patch(it);
      return next;
    }
  }
  return items;
}

function patchStep(
  items: ChatItem[],
  callId: string,
  patch: (s: AssistantStep) => AssistantStep,
): ChatItem[] {
  for (let i = items.length - 1; i >= 0; i--) {
    const it = items[i];
    if (it.kind === "db_step" && it.id === callId) {
      const next = items.slice();
      next[i] = { ...it, step: patch(it.step) };
      return next;
    }
  }
  return items;
}

function closeReplies(items: ChatItem[]): ChatItem[] {
  return items.some((i) => i.kind === "reply" && !i.done)
    ? items.map((i) =>
        i.kind === "reply" && !i.done ? { ...i, done: true } : i,
      )
    : items;
}

/** A chat reopened from History, as chat items (AC-29). */
function historyItems(items: AiHistoryItem[]): ChatItem[] {
  return items.map((it, i): ChatItem => {
    const id = `history-${i}`;
    switch (it.kind) {
      case "user":
        return {
          kind: "user",
          id,
          text: it.text,
          at: it.at,
          ...(it.label ? { label: it.label } : {}),
        };
      case "reply":
        return { kind: "reply", id, text: it.text, at: it.at, done: true };
      case "step":
        return {
          kind: "app_step",
          id,
          label: `Used ${it.tool}`,
          ok: true,
          at: it.at,
        };
    }
  });
}

/** Folds one event from the session into the chat. Events for other
 *  kinds of session are ignored. */
export function applyChatEvent(state: ChatState, ev: AiEvent): ChatState {
  switch (ev.type) {
    case "ready":
      return {
        ...state,
        status: state.status === "starting" ? "ready" : state.status,
        models: ev.models,
        currentModel: ev.current_model ?? null,
        supports: ev.supports,
      };
    case "message_start":
      return {
        ...state,
        items: [
          ...state.items,
          { kind: "reply", id: ev.id, text: "", at: ev.at, done: false },
        ],
      };
    case "text_delta":
      if (!ev.id) return state;
      return {
        ...state,
        items: patchReply(state.items, ev.id, (r) => ({
          ...r,
          text: r.text + ev.text,
        })),
      };
    case "message_end":
      return {
        ...state,
        items: patchReply(state.items, ev.id, (r) => ({ ...r, done: true })),
      };
    case "app_step":
      return {
        ...state,
        items: [
          ...state.items,
          {
            kind: "app_step",
            id: ev.id,
            label: ev.label,
            target: ev.target,
            ok: ev.ok,
            at: ev.at,
            ...(ev.undo ? { undo: "available" as const } : {}),
          },
        ],
      };
    case "card":
      return {
        ...state,
        items: [
          ...state.items,
          {
            kind: "connect_card",
            id: ev.request_id,
            card: ev.payload,
            state: "open",
          },
        ],
      };
    case "card_cleared":
      return {
        ...state,
        items: state.items.map((i) =>
          i.kind === "connect_card" && i.id === ev.request_id
            ? { ...i, state: "closed" }
            : i,
        ),
      };
    case "step_started":
      return {
        ...state,
        items: [
          ...state.items,
          {
            kind: "db_step",
            id: ev.call_id,
            step: {
              call_id: ev.call_id,
              tool: ev.tool,
              statement: ev.statement,
              status: "running",
            },
            conn_id: ev.conn_id ?? null,
            database: ev.database ?? null,
          },
        ],
      };
    case "step_finished":
      return {
        ...state,
        items: patchStep(state.items, ev.call_id, (s) => ({
          ...s,
          status: ev.status,
          elapsed_ms: ev.elapsed_ms,
          preview: ev.preview,
        })),
      };
    case "write_proposed":
      return {
        ...state,
        items: [
          ...state.items,
          {
            kind: "db_step",
            id: ev.call_id,
            step: {
              call_id: ev.call_id,
              tool: "propose_write",
              statement: ev.statement,
              status: "running",
              write: { reason: ev.reason, state: "pending" },
            },
            conn_id: ev.conn_id ?? null,
            database: ev.database ?? null,
          },
        ],
      };
    case "write_resolved":
      return {
        ...state,
        items: patchStep(state.items, ev.call_id, (s) =>
          s.write
            ? {
                ...s,
                write: {
                  ...s.write,
                  state: ev.status,
                  rows_affected: ev.rows_affected,
                  error: ev.error,
                },
              }
            : s,
        ),
      };
    case "user_message":
      return {
        ...state,
        status: state.status === "ready" ? "working" : state.status,
        items: [
          ...state.items,
          {
            kind: "user",
            id: ev.id,
            text: ev.text,
            at: ev.at,
            ...(ev.label ? { label: ev.label } : {}),
            ...(ev.detail ? { detail: ev.detail } : {}),
            ...(ev.chips?.length ? { chips: ev.chips } : {}),
          },
        ],
      };
    case "thinking": {
      const row: ChatItem = {
        kind: "thinking",
        id: ev.id,
        at: ev.at,
        done: ev.done,
        ...(ev.duration_ms != null ? { durationMs: ev.duration_ms } : {}),
        ...(ev.text ? { text: ev.text } : {}),
      };
      const at = state.items.findIndex(
        (i) => i.kind === "thinking" && i.id === ev.id,
      );
      if (at < 0) return { ...state, items: [...state.items, row] };
      const items = state.items.slice();
      items[at] = row;
      return { ...state, items };
    }
    case "queue":
      return { ...state, queue: ev.items, queuePaused: ev.paused };
    case "blocked":
      return {
        ...state,
        items: [
          ...state.items,
          { kind: "blocked", id: localId("blocked"), tool: ev.tool },
        ],
      };
    case "notice":
      return {
        ...state,
        items: [
          ...state.items,
          { kind: "notice", id: localId("notice"), text: ev.text },
        ],
      };
    case "turn_end":
      return {
        ...state,
        items: closeReplies(state.items),
        status: state.status === "working" ? "ready" : state.status,
        usage: ev.usage ?? state.usage,
      };
    case "auth_required":
      // The per tab path's sign in buttons never reach this chat.
      if (!ev.agent || !ev.command) return state;
      return {
        ...state,
        items: closeReplies(state.items),
        status: "signing_in",
        signIn: {
          agent: ev.agent,
          reason: ev.reason ?? "",
          command: ev.command,
        },
      };
    case "agent_session":
      return { ...state, agentSessionId: ev.id };
    case "history_loaded":
      return { ...state, items: historyItems(ev.items) };
    case "tripwire":
      return { ...state, items: closeReplies(state.items), status: "stopped" };
    case "exited":
      return {
        ...state,
        items: closeReplies(state.items),
        // A sign in card or the tripwire already says why it ended.
        status:
          state.status === "stopped" || state.status === "signing_in"
            ? state.status
            : "exited",
        exited: { code: ev.code, tail: ev.tail, canResume: ev.can_resume },
      };
    default:
      return state;
  }
}

interface ChatStore extends ChatState {
  /** The composer's text: kept while the panel is closed (AC-22). */
  draft: string;
  setDraft: (draft: string) => void;
  /** The `@` chips on the draft, kept with it (AC-25). */
  chips: AiChip[];
  setChips: (chips: AiChip[]) => void;
  /** Follow (AC-11): the view moves to what the agent opens. Loaded from
   *  `AiSettings.follow_agent`. */
  follow: boolean;
  setFollow: (follow: boolean) => void;
  /** A new session is starting. `keep` keeps the chat on screen (Resume,
   *  or Retry after signing in). */
  begin: (sessionId: string | null, keep?: boolean) => void;
  /** Cmd+K, Explain and Fix with AI from an editor tab, waiting for the
   *  panel to send them (AC-32). */
  editorRequests: AiOutgoing[];
  requestEditor: (out: AiOutgoing) => void;
  takeEditorRequests: () => AiOutgoing[];
  started: (sessionId: string) => void;
  failed: (message: string) => void;
  /** Sending failed: a short notice in the chat. */
  unsent: (message: string) => void;
  apply: (events: AiEvent[]) => void;
  /** Your answer to a write card is on its way (running, or failed to
   *  reach the session). */
  patchWrite: (callId: string, patch: Partial<AssistantWrite>) => void;
  /** Patches one item by id (a card's or an Undo's progress). */
  patchItem: (id: string, patch: (item: ChatItem) => ChatItem) => void;
  reset: () => void;
}

export const useAssistantChat = create<ChatStore>()((set, get) => ({
  ...EMPTY_CHAT,
  draft: "",
  setDraft: (draft) => set({ draft }),
  chips: [],
  setChips: (chips) => set({ chips }),
  follow: true,
  setFollow: (follow) => set({ follow }),
  begin: (sessionId, keep) =>
    set((s) => ({
      ...EMPTY_CHAT,
      sessionId,
      status: "starting",
      ...(keep ? { items: s.items, agentSessionId: s.agentSessionId } : {}),
    })),
  editorRequests: [],
  requestEditor: (out) =>
    set((s) => ({ editorRequests: [...s.editorRequests, out] })),
  takeEditorRequests: () => {
    const taken = get().editorRequests;
    if (taken.length) set({ editorRequests: [] });
    return taken;
  },
  started: (sessionId) => set({ sessionId }),
  failed: (message) => set({ ...EMPTY_CHAT, status: "none", error: message }),
  unsent: (message) =>
    set((s) => ({
      items: [
        ...s.items,
        { kind: "notice", id: localId("notice"), text: message },
      ],
    })),
  apply: (events) =>
    set((s) => {
      let next: ChatState = s;
      for (const ev of events) next = applyChatEvent(next, ev);
      return next;
    }),
  patchWrite: (callId, patch) =>
    set((s) => ({
      items: patchStep(s.items, callId, (step) =>
        step.write ? { ...step, write: { ...step.write, ...patch } } : step,
      ),
    })),
  patchItem: (id, patch) =>
    set((s) => ({
      items: s.items.map((i) => (i.id === id ? patch(i) : i)),
    })),
  reset: () => set({ ...EMPTY_CHAT }),
}));
