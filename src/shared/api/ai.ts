// The AI query assistant's Tauri commands (spec 0026). Desktop only: the web
// build shows no assistant and every call here throws there (AC-22).
import { invoke, Channel } from "@tauri-apps/api/core";
import { serverUnsupported } from "./dispatch";
import type { QueryChunk } from "./streaming";
import type { QueryResult } from "./types";

export type AiProviderKind = "agent" | "api";
export type AiAgentKind = "claude" | "codex" | "gemini" | "opencode" | "custom";
export type AiApiKind = "anthropic" | "openai" | "gemini" | "openai_compat";
export type AiAccess = "off" | "schema" | "schema_results";

export interface AiProviderConfig {
  id: string;
  kind: AiProviderKind;
  label: string;
  agent?: AiAgentKind;
  command?: string;
  args?: string[];
  api?: AiApiKind;
  base_url?: string;
  model?: string;
}

export interface AiSettings {
  version: number;
  enabled: boolean;
  setup_done: boolean;
  default_provider_id: string | null;
  max_tool_calls: number;
  read_timeout_secs: number;
  providers: AiProviderConfig[];
  /** The view each installed agent opens in, by provider id. Missing
   *  means chat. Rust keeps it on save; `aiViewSet` changes it. */
  agent_views?: Record<string, AiAgentView>;
  /** The view moves to what the agent opens (spec 0029 AC-11). */
  follow_agent: boolean;
}

/** The settings plus which providers have a saved key. The key itself never
 *  comes back from Rust. */
export interface AiSettingsView extends AiSettings {
  has_key: Record<string, boolean>;
}

export type AiStepStatus = "ok" | "refused" | "failed" | "timeout";
export type AiWriteStatus = "ran" | "rejected" | "failed" | "stopped";

/** What a `run_read_query` step carries: exactly what the model was sent
 *  (at most 50 rows, cells clipped at 500 characters). */
export interface AiReadPreview {
  columns: string[];
  rows: (string | null)[][];
  total_rows: number;
  truncated: boolean;
  elapsed_ms: number;
}
/** Where an installed agent is: the first start also downloads its adapter. */
export type AiAgentState = "starting" | "ready" | "needs_auth";

/** A sign in method an installed agent offers (AC-17). */
export interface AiAuthMethod {
  id: string;
  name: string;
  description?: string;
}

export type AiDetectStatus = "found" | "not_locked" | "not_found" | "error";

/** One known agent as detection found it (AC-3). */
export interface AiDetectedAgent {
  agent: Exclude<AiAgentKind, "custom">;
  label: string;
  path: string | null;
  version: string | null;
  status: AiDetectStatus;
  note: string | null;
  /** The terminal command that signs it in. */
  sign_in: string;
}

export type AiDoneReason = "finished" | "stopped" | "limit" | "error";

/** An installed agent's chat view or its raw terminal (spec 0027). */
export type AiAgentView = "chat" | "terminal";

/** What the header and chat can offer for an agent, from its profile. */
export interface AiAgentProfile {
  /** A log reader exists, so the chat view can show. */
  chat: boolean;
  models: string[];
  /** `/model <name>` works; otherwise a pick opens the agent's picker. */
  model_arg: boolean;
  model_picker: boolean;
  /** As the agent's log names them, in the order the mode key cycles. */
  modes: string[];
  mode_opens_screen: boolean;
  has_mode: boolean;
  /** Allow and Deny can answer a permission prompt. */
  answers: boolean;
}

export type AiWaitingKind = "permission" | "question" | "maybe";
export type AiAgentToolStatus = "running" | "ok" | "failed";

/** One chat item parsed from the agent's own session log. */
export type AiChatItem =
  | { kind: "user"; text: string }
  | { kind: "reply"; text: string }
  | {
      kind: "agent_tool";
      id: string;
      name: string;
      summary: string;
      status: AiAgentToolStatus;
    }
  | { kind: "notice"; text: string };

export type AiAgentAction =
  | { type: "set_model"; name: string }
  | { type: "cycle_mode" }
  | { type: "slash"; command: string }
  | { type: "allow" }
  | { type: "deny" }
  | { type: "interrupt" }
  | { type: "clear" };

/** A slash menu entry: a built in, or yours found on disk. */
export interface AiAgentCommand {
  name: string;
  description: string;
  source: "builtin" | "user" | "workspace";
  opens_screen: boolean;
}

export type AiEvent =
  /** `id` names the reply on the app wide chat (spec 0029). */
  | { type: "text_delta"; id?: string; text: string }
  | {
      type: "step_started";
      call_id: string;
      tool: string;
      statement: string;
      /** The connection it ran on: set on the app wide chat. */
      conn_id?: string;
      database?: string;
    }
  | {
      type: "step_finished";
      call_id: string;
      status: AiStepStatus;
      elapsed_ms: number;
      preview?: unknown;
    }
  | {
      type: "write_proposed";
      call_id: string;
      statement: string;
      reason: string;
      conn_id?: string;
      database?: string;
    }
  | {
      type: "write_resolved";
      call_id: string;
      status: AiWriteStatus;
      rows_affected?: number;
      error?: string;
    }
  | { type: "editor_suggestion"; text: string; note: string }
  | { type: "usage"; input_tokens: number; output_tokens: number }
  | { type: "error"; kind: string; message: string; stderr_tail?: string }
  | { type: "agent_state"; state: AiAgentState }
  /** On the app wide chat `methods` is empty and `agent` and `reason`
   *  say who and why (spec 0029 AC-28). */
  | {
      type: "auth_required";
      methods: AiAuthMethod[];
      command?: string;
      agent?: string;
      reason?: string;
    }
  /** Terminal output from an installed agent (spec 0027), base64. */
  | { type: "pty_output"; data: string }
  /** The agent's CLI exited on its own. */
  | { type: "exited"; code: number | null; tail: string; can_resume: boolean }
  /** The agent's own id for the chat: Resume and Retry continue it. */
  | { type: "agent_session"; id: string }
  /** A chat picked from History, before it resumes. */
  | { type: "history_loaded"; items: AiHistoryItem[] }
  | { type: "agent_profile"; profile: AiAgentProfile }
  /** The agent's session log was found; a new id is a new conversation. */
  | { type: "log_attached"; agent_session_id: string }
  | { type: "chat_item"; item: AiChatItem }
  | { type: "agent_status"; model?: string; mode?: string; busy: boolean }
  | { type: "waiting"; kind: AiWaitingKind; text: string }
  | { type: "waiting_cleared" }
  | { type: "done"; reason: AiDoneReason }
  // The app wide chat (spec 0029).
  | {
      type: "ready";
      models: AiModel[];
      current_model?: string;
      supports: AiSupports;
    }
  | { type: "message_start"; id: string; at: number }
  | { type: "message_end"; id: string }
  | {
      type: "app_action";
      request_id: string;
      action: string;
      args: Record<string, unknown>;
    }
  | {
      type: "app_step";
      id: string;
      action: string;
      label: string;
      target?: { conn_id: string; tab: string | null };
      ok: boolean;
      at: number;
      /** A setting change `aiSettingUndo` can put back. */
      undo?: boolean;
    }
  | {
      type: "card";
      request_id: string;
      kind: "connect";
      payload: AiConnectCard;
    }
  | { type: "card_cleared"; request_id: string }
  | { type: "blocked"; tool: string }
  | { type: "tripwire"; tool: string }
  | { type: "turn_end"; usage?: AiChatUsage }
  /** Your message as it went to the agent: sent now or out of the queue. */
  | {
      type: "user_message";
      id: string;
      text: string;
      label?: string;
      detail?: string;
      chips?: string[];
      at: number;
    }
  | {
      type: "thinking";
      id: string;
      done: boolean;
      duration_ms?: number;
      text?: string;
      at: number;
    }
  | { type: "queue"; items: AiQueued[]; paused: boolean }
  | { type: "notice"; text: string };

/** One past chat in History (spec 0029 AC-29). */
export interface AiHistoryEntry {
  id: string;
  title: string;
  updated_at: number;
}

/** One row of a reopened chat: steps keep their tool only. */
export type AiHistoryItem =
  | { kind: "user"; text: string; label?: string; at: number }
  | { kind: "reply"; text: string; at: number }
  | { kind: "step"; tool: string; at: number };

/** A message waiting for the turn to end (spec 0029 AC-26). */
export interface AiQueued {
  id: string;
  text: string;
  label?: string;
}

/** What a chat message asks for; every mode but `chat` names a tab. */
export type AiSendMode = "chat" | "cmdk" | "explain" | "fix";

/** A table, view or collection picked from the `@` menu (AC-25). */
export interface AiChip {
  conn_id: string;
  kind: "table" | "view" | "collection";
  database?: string;
  schema?: string;
  name: string;
}

/** One message on the app wide chat. Rust adds the app state block, the
 *  chips' columns and the mode's template. */
export interface AiOutgoing {
  text: string;
  chips?: AiChip[];
  mode?: AiSendMode;
  tab_id?: string;
  editor_text?: string;
  selection?: string;
  /** Fix only: the statement that failed and the database error. */
  statement?: string;
  last_error?: string;
}

/** What a connect card shows (spec 0029 AC-17). */
export interface AiConnectCard {
  name: string;
  engine: string;
  label: string | null;
  reason: string;
}

export interface AiModel {
  id: string;
  label: string;
}

export interface AiSupports {
  interrupt: boolean;
  /** History can list this agent's past chats (AC-29). */
  history: boolean;
  resume: boolean;
  usage: boolean;
}

export interface AiChatUsage {
  used: number;
  window?: number;
  cost?: number;
}

/** What the webview reports with each chat message. Rust adds the saved
 *  connections, drops every connection at access Off and renders the app
 *  state block from it (spec 0029 AC-7). No editor text or grid values. */
export interface AiAppStateIn {
  active_conn_id: string | null;
  open: {
    conn_id: string;
    database: string | null;
    tabs: {
      id: string;
      kind: string;
      title: string;
      object: string | null;
      agent: boolean;
    }[];
    active_tab: string | null;
  }[];
}

export type AiMode = "generate" | "explain" | "fix" | "task" | "chat";

export interface AiSendRequest {
  mode: AiMode;
  text: string;
  editor_text?: string;
  selection?: string;
  last_error?: string;
}

/** The default model for a new Anthropic provider (kept in step with
 *  `ANTHROPIC_DEFAULT_MODEL` in `src-tauri/src/ai/mod.rs`). */
export const ANTHROPIC_DEFAULT_MODEL = "claude-opus-5-5";

/** The API key providers you can add. `model` is the first pick before
 *  the provider's own list replaces it (an OpenAI compatible server names
 *  its own, so you type it). */
export const AI_API_KINDS: Record<
  AiApiKind,
  { label: string; model: string; placeholder: string; key_optional: boolean }
> = {
  anthropic: {
    label: "Anthropic",
    model: ANTHROPIC_DEFAULT_MODEL,
    placeholder: "sk-ant-…",
    key_optional: false,
  },
  openai: {
    label: "OpenAI",
    model: "gpt-5",
    placeholder: "sk-…",
    key_optional: false,
  },
  gemini: {
    label: "Gemini",
    model: "gemini-2.5-pro",
    placeholder: "AIza…",
    key_optional: false,
  },
  openai_compat: {
    label: "OpenAI compatible",
    model: "",
    placeholder: "Optional",
    key_optional: true,
  },
};

/** A new API key provider of `api`. */
export function aiApiProvider(
  api: AiApiKind,
  extra: { model?: string; base_url?: string; label?: string } = {},
): AiProviderConfig {
  const kind = AI_API_KINDS[api];
  return {
    id: crypto.randomUUID(),
    kind: "api",
    api,
    label: extra.label || kind.label,
    model: extra.model || kind.model,
    ...(extra.base_url ? { base_url: extra.base_url } : {}),
  };
}

/** The saveable settings out of a view (drops `has_key`). */
export function aiSettingsOf(view: AiSettingsView): AiSettings {
  return {
    version: view.version,
    enabled: view.enabled,
    setup_done: view.setup_done,
    default_provider_id: view.default_provider_id,
    max_tool_calls: view.max_tool_calls,
    read_timeout_secs: view.read_timeout_secs,
    providers: view.providers,
    follow_agent: view.follow_agent,
  };
}

export async function aiSettingsGet(): Promise<AiSettingsView> {
  serverUnsupported();
  return invoke("ai_settings_get");
}

export async function aiSettingsSave(
  settings: AiSettings,
): Promise<AiSettingsView> {
  serverUnsupported();
  return invoke("ai_settings_save", { settings });
}

export async function aiKeySet(providerId: string, key: string): Promise<void> {
  serverUnsupported();
  return invoke("ai_key_set", { providerId, key });
}

export async function aiKeyDelete(providerId: string): Promise<void> {
  serverUnsupported();
  return invoke("ai_key_delete", { providerId });
}

/** The provider's own model list and the one to preselect (spec 0026
 *  AC-4). Fails with `disabled` while the assistant is off, so nothing
 *  reaches a provider before you turn it on. */
export async function aiListModels(
  providerId: string,
): Promise<{ models: AiModel[]; default: string }> {
  serverUnsupported();
  return invoke("ai_list_models", { providerId });
}

/** A connection's AI access level (AC-12). */
export interface AiAccessView {
  level: AiAccess;
  /** False when the level follows the connection's label. */
  explicit: boolean;
  /** Only a saved local connection can change its level. */
  saved: boolean;
  production: boolean;
  /** The default provider's label, named in the Production confirm. */
  provider_label: string | null;
  /** The saved entry Rust reports for this connection (spec 0030 AC-8):
   *  the one the picker changes. */
  saved_name: string | null;
  /** Every other saved entry for the same target and its level (AC-9). */
  also: { name: string; level: AiAccess }[];
}

export const AI_ACCESS_LABELS: Record<AiAccess, string> = {
  off: "Off",
  schema: "Schema only",
  schema_results: "Schema and results",
};

/** By `connId` for an open connection (Rust resolves its saved entries);
 *  `savedName` only for a closed saved entry. */
export async function aiAccessGet(args: {
  connId?: string;
  savedName?: string;
}): Promise<AiAccessView> {
  serverUnsupported();
  return invoke("ai_access_get", {
    connId: args.connId ?? null,
    savedName: args.savedName ?? null,
  });
}

/** The one line hint for each level, shown wherever a level is picked. */
export const AI_ACCESS_HINTS: Record<AiAccess, string> = {
  off: "The assistant is unavailable here.",
  schema: "Names, columns and types. No rows leave.",
  schema_results: "Also up to 50 rows from each read it runs.",
};

/** A webview event fired after every level change (spec 0031), so the
 *  chat's Off note and the Settings list read the level again. */
export const AI_ACCESS_CHANGED = "ai-access-changed";

/** Sets a saved entry's level; `null` clears it so the entry follows its
 *  label again (spec 0031 AC-2). Fails with `needs_production_ack` when
 *  raising a Production connection to Schema and results before the
 *  confirm was shown. Resolves to the new effective level. */
export async function aiAccessSet(
  savedName: string,
  level: AiAccess | null,
  productionAck = false,
): Promise<AiAccess> {
  serverUnsupported();
  const next = await invoke<AiAccess>("ai_access_set", {
    savedName,
    level,
    productionAck,
  });
  window.dispatchEvent(new Event(AI_ACCESS_CHANGED));
  return next;
}

/** One saved connection in Settings → AI (spec 0031 AC-1). */
export interface AiAccessRow {
  name: string;
  kind: string;
  label: string | null;
  /** The entry's own effective level. */
  level: AiAccess;
  /** False when the level follows the label. */
  explicit: boolean;
  production: boolean;
  /** Other saved entries on the same target (AC-4). */
  siblings: { name: string; level: AiAccess }[];
}

/** An open connection that matches no saved entry (AC-5), read only. */
export interface AiUnsavedRow {
  conn_id: string;
  name: string;
  kind: string;
  label: string | null;
  level: AiAccess;
}

export interface AiAccessList {
  saved: AiAccessRow[];
  unsaved: AiUnsavedRow[];
  provider_label: string | null;
}

/** Every saved connection's level plus open unsaved ones. Local files only:
 *  it starts nothing, so it works with the assistant off (AC-8). */
export async function aiAccessList(): Promise<AiAccessList> {
  serverUnsupported();
  return invoke("ai_access_list");
}

export async function aiSessionStart(args: {
  connId: string;
  database?: string;
  schema?: string;
  providerId?: string;
  sourceTabId: string;
  /** The fitted terminal size, for an installed agent. */
  cols?: number;
  rows?: number;
  onEvent: (event: AiEvent) => void;
}): Promise<string> {
  serverUnsupported();
  const onEvent = new Channel<AiEvent>();
  onEvent.onmessage = args.onEvent;
  return invoke("ai_session_start", {
    connId: args.connId,
    database: args.database ?? null,
    schema: args.schema ?? null,
    providerId: args.providerId ?? null,
    sourceTabId: args.sourceTabId,
    cols: args.cols ?? null,
    rows: args.rows ?? null,
    onEvent,
  });
}

export async function aiSend(
  sessionId: string,
  request: AiSendRequest,
): Promise<void> {
  serverUnsupported();
  return invoke("ai_send", { sessionId, request });
}

/** Your answer to a write card. `text` is the statement after bind values,
 *  once the run gate passed; Rust runs it on the normal path. */
export async function aiWriteResolve(
  sessionId: string,
  callId: string,
  decision: "run" | "reject",
  text?: string,
): Promise<void> {
  serverUnsupported();
  return invoke("ai_write_resolve", {
    sessionId,
    callId,
    decision,
    text: text ?? null,
  });
}

/** Finds Claude Code, Codex and Gemini CLI. Runs only `--version`, so it
 *  is safe while the assistant is off. */
export async function aiDetectAgents(): Promise<AiDetectedAgent[]> {
  serverUnsupported();
  return invoke("ai_detect_agents");
}

/** Signs an installed agent in with one of its methods, or tries again
 *  (no method) after you signed in from a terminal. */
export async function aiAuthenticate(
  sessionId: string,
  methodId?: string,
): Promise<void> {
  serverUnsupported();
  return invoke("ai_authenticate", { sessionId, methodId: methodId ?? null });
}

/** Keys typed in an installed agent's terminal view. */
export async function aiPtyInput(
  sessionId: string,
  data: string,
): Promise<void> {
  serverUnsupported();
  return invoke("ai_pty_input", { sessionId, data });
}

export async function aiPtyResize(
  sessionId: string,
  cols: number,
  rows: number,
): Promise<void> {
  serverUnsupported();
  return invoke("ai_pty_resize", { sessionId, cols, rows });
}

/** The terminal output Rust kept (up to 2 MB), base64, for a view that
 *  mounts after the agent started. */
export async function aiPtySnapshot(sessionId: string): Promise<string> {
  serverUnsupported();
  return invoke("ai_pty_snapshot", { sessionId });
}

/** A header or waiting card action on an installed agent. `opens_screen`
 *  says the CLI drew one of its own screens: show the terminal. */
export async function aiAgentAction(
  sessionId: string,
  action: AiAgentAction,
): Promise<{ opens_screen: boolean }> {
  serverUnsupported();
  return invoke("ai_agent_action", { sessionId, action });
}

export async function aiAgentCommands(
  sessionId: string,
): Promise<AiAgentCommand[]> {
  serverUnsupported();
  return invoke("ai_agent_commands", { sessionId });
}

/** Remembers the view an installed agent opens in. */
export async function aiViewSet(
  providerId: string,
  view: AiAgentView,
): Promise<void> {
  serverUnsupported();
  return invoke("ai_view_set", { providerId, view });
}

export async function aiStop(sessionId: string): Promise<void> {
  serverUnsupported();
  return invoke("ai_stop", { sessionId });
}

export async function aiSessionEnd(sessionId: string): Promise<void> {
  serverUnsupported();
  return invoke("ai_session_end", { sessionId });
}

/** Starts the app wide chat (spec 0029), ending the one before it. */
export async function aiChatStart(args: {
  providerId?: string;
  /** Continues one of the agent's sessions. */
  resumeId?: string;
  /** Sends that session's transcript first (a History pick). */
  showHistory?: boolean;
  onEvent: (event: AiEvent) => void;
}): Promise<string> {
  serverUnsupported();
  const onEvent = new Channel<AiEvent>();
  onEvent.onmessage = args.onEvent;
  return invoke("ai_chat_start", {
    providerId: args.providerId ?? null,
    resumeId: args.resumeId ?? null,
    showHistory: args.showHistory ?? null,
    onEvent,
  });
}

/** Past chats for a provider, newest first, up to 50 (spec 0029 AC-29). */
export async function aiSessionsList(
  providerId: string,
): Promise<AiHistoryEntry[]> {
  serverUnsupported();
  return invoke("ai_sessions_list", { providerId });
}

export async function aiSessionDelete(
  providerId: string,
  id: string,
): Promise<void> {
  serverUnsupported();
  return invoke("ai_session_delete", { providerId, id });
}

/** Clear history (AC-31): saved key chats and the assistant's agent
 *  sessions. */
export async function aiHistoryClear(): Promise<{
  deleted: number;
  hidden: number;
}> {
  serverUnsupported();
  return invoke("ai_history_clear");
}

/** Sends a message, or queues it while the agent works. */
export async function aiChatSend(
  sessionId: string,
  message: AiOutgoing,
  appState: AiAppStateIn,
): Promise<{ message_id: string; queued: boolean }> {
  serverUnsupported();
  return invoke("ai_chat_send", { sessionId, message, appState });
}

/** Retry on a reply: `messageId` is your message before it. */
export async function aiRetry(
  sessionId: string,
  messageId: string,
): Promise<{ message_id: string; queued: boolean }> {
  serverUnsupported();
  return invoke("ai_retry", { sessionId, messageId });
}

/** Edit, Remove or Send now on a queued message. */
export async function aiQueueUpdate(
  sessionId: string,
  messageId: string,
  change: { text?: string; remove?: boolean; sendNow?: boolean },
): Promise<void> {
  serverUnsupported();
  return invoke("ai_queue_update", {
    sessionId,
    messageId,
    text: change.text ?? null,
    remove: change.remove ?? null,
    sendNow: change.sendNow ?? null,
  });
}

/** The model for the next turn; Rust remembers it for the provider. */
export async function aiModelSet(
  sessionId: string,
  model: string,
): Promise<string> {
  serverUnsupported();
  return invoke("ai_model_set", { sessionId, model });
}

export async function aiAppActionResult(
  sessionId: string,
  requestId: string,
  answer: { ok: true; result: unknown } | { ok: false; error: string },
): Promise<void> {
  serverUnsupported();
  return invoke("ai_app_action_result", {
    sessionId,
    requestId,
    ok: answer.ok,
    result: answer.ok ? answer.result : null,
    error: answer.ok ? null : answer.error,
  });
}

/** Your answer to a card in the chat. */
export async function aiCardAnswer(
  sessionId: string,
  requestId: string,
  decision: "connect" | "cancel",
): Promise<void> {
  serverUnsupported();
  return invoke("ai_card_answer", { sessionId, requestId, decision });
}

/** Undo on a setting step: the old value comes back. */
export async function aiSettingUndo(
  sessionId: string,
  stepId: string,
): Promise<unknown> {
  serverUnsupported();
  return invoke("ai_setting_undo", { sessionId, stepId });
}

/** The agent tab's run (spec 0029 AC-12): `statement` streams into the
 *  tab's grid through `onChunk`, read only and as one statement whatever
 *  the connection's flag, for the pending `run_in_tab` request only. */
export async function aiTabRun(args: {
  sessionId: string;
  requestId: string;
  connId: string;
  database: string | null;
  schema: string | null;
  statement: string;
  runId: string | null;
  onChunk: (chunk: QueryChunk) => void;
}): Promise<QueryResult> {
  serverUnsupported();
  const channel = new Channel<QueryChunk>();
  channel.onmessage = args.onChunk;
  return invoke("ai_tab_run", {
    sessionId: args.sessionId,
    requestId: args.requestId,
    connId: args.connId,
    database: args.database,
    schema: args.schema,
    statement: args.statement,
    runId: args.runId,
    channel,
  });
}

/** The short code at the front of a command error (`disabled`,
 *  `provider_not_ready`, `invalid_provider: …`). */
export function aiErrorCode(e: unknown): string {
  const text = e instanceof Error ? e.message : String(e);
  return text.split(":")[0].trim();
}

/** Whether `p` can answer now: an installed agent is checked when its
 *  session starts; an API provider needs its key, except an OpenAI
 *  compatible one, which needs its base URL. */
export function aiProviderReady(
  view: AiSettingsView,
  p: AiProviderConfig | undefined,
): boolean {
  if (!p) return false;
  if (p.kind === "agent") return true;
  if (p.api === "openai_compat") return !!p.base_url?.trim();
  return !!p.api && !!view.has_key[p.id];
}

/** A provider for an installed agent. `command` is a path override for a
 *  known agent, or the whole command of a custom one. */
export function aiAgentProvider(
  agent: AiAgentKind,
  label: string,
  command?: string,
  args?: string[],
): AiProviderConfig {
  return {
    id: crypto.randomUUID(),
    kind: "agent",
    agent,
    label,
    ...(command ? { command } : {}),
    ...(args?.length ? { args } : {}),
  };
}

/** Splits a typed argument line on spaces, keeping quoted parts whole. */
export function splitArgs(line: string): string[] {
  const out: string[] = [];
  const re = /"([^"]*)"|'([^']*)'|(\S+)/g;
  let m: RegExpExecArray | null;
  while ((m = re.exec(line))) out.push(m[1] ?? m[2] ?? m[3]);
  return out;
}
