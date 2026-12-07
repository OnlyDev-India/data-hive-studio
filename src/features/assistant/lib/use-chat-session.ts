// The app wide chat's session (spec 0029): starts it the first time the
// panel opens with the assistant on, keeps it while the panel is closed,
// and sends each message with the app state. Events land in the chat store
// at most once per animation frame (AC-20); app actions run at once.
import { useCallback, useEffect, useRef, useState } from "react";
import {
  aiAppActionResult,
  aiChatSend,
  aiChatStart,
  aiErrorCode,
  aiModelSet,
  aiQueueUpdate,
  aiRetry,
  aiSessionEnd,
  aiSettingsGet,
  aiStop,
  type AiEvent,
  type AiOutgoing,
  type AiSettingsView,
} from "@/shared/api/ai";
import { useAssistantChat } from "@/shared/store/assistant-chat";
import { buildAppState } from "./app-state";
import { runAppAction } from "./app-actions";
import { installTypingGuard } from "./focus-guard";

const START_ERRORS: Record<string, string> = {
  assistant_off: "The assistant is off. Turn it on in Settings → AI.",
  provider_not_ready: "Pick an agent in Settings → AI first.",
  unsupported_provider:
    "This OpenAI compatible provider has no base URL yet. Add it in Settings → AI.",
  agent_not_locked:
    "DH Studio can't switch this agent's own tools off yet, so it isn't offered. Pick another in Settings → AI.",
  agent_not_found:
    "The agent was not found on this machine. Install it, or set its path in Settings → AI.",
  spawn_failed: "The agent could not be started.",
  not_found: "That chat is no longer there.",
  unsupported: "This agent has no History.",
};

const SEND_ERRORS: Record<string, string> = {
  not_ready: "The agent is still starting.",
  tab_not_visible:
    "That tab's connection is hidden from the assistant (AI access is Off).",
  no_tab: "Open an editor tab first.",
  not_found: "That message is no longer there.",
  unsupported: "The agent does not offer that model.",
  session_ended: "This chat has ended. Start a new chat.",
  assistant_off: "The assistant is off.",
};

function message(table: Record<string, string>, e: unknown): string {
  const code = aiErrorCode(e);
  return table[code] ?? (e instanceof Error ? e.message : String(e));
}

export function useChatSession(open: boolean) {
  const [settings, setSettings] = useState<AiSettingsView | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const sessionId = useAssistantChat((s) => s.sessionId);
  const status = useAssistantChat((s) => s.status);
  const queue = useRef<AiEvent[]>([]);
  const frame = useRef<number | null>(null);
  const live = useRef<string | null>(null);

  // Settings load on the first open; nothing starts while the panel was
  // never opened (AC-2).
  useEffect(() => {
    if (!open || settings) return;
    let cancelled = false;
    installTypingGuard();
    aiSettingsGet()
      .then((v) => {
        if (cancelled) return;
        setSettings(v);
        useAssistantChat.getState().setFollow(v.follow_agent ?? true);
      })
      .catch((e) => !cancelled && setLoadError(String(e)));
    return () => {
      cancelled = true;
    };
  }, [open, settings]);

  const flush = useCallback(() => {
    frame.current = null;
    const events = queue.current;
    queue.current = [];
    if (events.length) useAssistantChat.getState().apply(events);
  }, []);

  const onEvent = useCallback(
    (id: string | null, ev: AiEvent) => {
      if (ev.type === "app_action") {
        const sid = id ?? live.current;
        const ctx = sid
          ? { sessionId: sid, requestId: ev.request_id }
          : undefined;
        void runAppAction(ev.action, ev.args, ctx).then((answer) => {
          if (sid)
            void aiAppActionResult(sid, ev.request_id, answer).catch(() => {});
        });
        return;
      }
      queue.current.push(ev);
      if (frame.current === null) frame.current = requestAnimationFrame(flush);
    },
    [flush],
  );

  /** Starts a session. `resumeId` continues one of the agent's sessions:
   *  `keep` leaves the chat on screen (Resume, Retry), `showHistory` draws
   *  that session's transcript first (a History pick). */
  const start = useCallback(
    async (
      opts: { resumeId?: string; showHistory?: boolean; keep?: boolean } = {},
    ) => {
      const chat = useAssistantChat.getState();
      chat.begin(null, opts.keep);
      // Events can arrive before the id comes back: route them by `live`.
      try {
        const id = await aiChatStart({
          resumeId: opts.resumeId,
          showHistory: opts.showHistory,
          onEvent: (ev) => onEvent(null, ev),
        });
        live.current = id;
        useAssistantChat.getState().started(id);
      } catch (e) {
        live.current = null;
        useAssistantChat.getState().failed(message(START_ERRORS, e));
      }
    },
    [onEvent],
  );

  const enabled = !!settings?.enabled;
  // The first open with the assistant on starts the chat; closing the
  // panel only hides it (AC-36).
  useEffect(() => {
    if (open && enabled && status === "none" && !sessionId) {
      const error = useAssistantChat.getState().error;
      if (!error) void start();
    }
  }, [open, enabled, status, sessionId, start]);

  /** Sends now, or queues while the agent works (AC-26). Your message
   *  shows once Rust hands it to the agent. False when it never left. */
  const send = useCallback(async (out: AiOutgoing) => {
    const id = live.current;
    if (!id || (!out.text.trim() && (out.mode ?? "chat") === "chat"))
      return false;
    try {
      await aiChatSend(id, out, buildAppState());
      return true;
    } catch (e) {
      useAssistantChat.getState().unsent(message(SEND_ERRORS, e));
      return false;
    }
  }, []);

  const retry = useCallback((userMessageId: string) => {
    const id = live.current;
    if (!id) return;
    void aiRetry(id, userMessageId).catch((e) =>
      useAssistantChat.getState().unsent(message(SEND_ERRORS, e)),
    );
  }, []);

  const updateQueued = useCallback(
    (
      messageId: string,
      change: { text?: string; remove?: boolean; sendNow?: boolean },
    ) => {
      const id = live.current;
      if (!id) return;
      void aiQueueUpdate(id, messageId, change).catch((e) =>
        useAssistantChat.getState().unsent(message(SEND_ERRORS, e)),
      );
    },
    [],
  );

  /** Applies to the next turn; Rust remembers the pick (AC-23). */
  const setModel = useCallback(async (model: string) => {
    const id = live.current;
    if (!id) return;
    const chat = useAssistantChat.getState();
    const before = chat.currentModel;
    useAssistantChat.setState({ currentModel: model });
    try {
      useAssistantChat.setState({ currentModel: await aiModelSet(id, model) });
    } catch (e) {
      useAssistantChat.setState({ currentModel: before });
      useAssistantChat.getState().unsent(message(SEND_ERRORS, e));
    }
  }, []);

  const stop = useCallback(() => {
    if (live.current) void aiStop(live.current);
  }, []);

  const newChat = useCallback(async () => {
    const id = live.current;
    live.current = null;
    if (id) await aiSessionEnd(id).catch(() => {});
    await start();
  }, [start]);

  const retryStart = useCallback(() => {
    void start();
  }, [start]);

  /** Ends this session and starts another on the agent's session `resumeId`
   *  (or a fresh one without it). */
  const restart = useCallback(
    async (opts: {
      resumeId?: string;
      showHistory?: boolean;
      keep?: boolean;
    }) => {
      const id = live.current;
      live.current = null;
      if (id) await aiSessionEnd(id).catch(() => {});
      await start(opts);
    },
    [start],
  );

  /** Resume on the exit banner, and Retry on the sign in card: the same
   *  conversation goes on when the agent recorded one (AC-28, AC-35). */
  const resume = useCallback(() => {
    const resumeId = useAssistantChat.getState().agentSessionId ?? undefined;
    void restart({ resumeId, keep: true });
  }, [restart]);

  /** A chat picked from History resumes with its transcript (AC-29). */
  const openPast = useCallback(
    (resumeId: string) => void restart({ resumeId, showHistory: true }),
    [restart],
  );

  // Cmd+K, Explain and Fix with AI from the editor (AC-32): sent once the
  // agent takes messages (queued in Rust while it works). While the
  // assistant is off the setup shows instead and the request is dropped.
  const requests = useAssistantChat((s) => s.editorRequests.length);
  useEffect(() => {
    if (!requests || !settings) return;
    if (!settings.enabled) {
      useAssistantChat.getState().takeEditorRequests();
      return;
    }
    if (status !== "ready" && status !== "working") return;
    for (const out of useAssistantChat.getState().takeEditorRequests())
      void send(out);
  }, [requests, settings, status, send]);

  useEffect(
    () => () => {
      if (frame.current !== null) cancelAnimationFrame(frame.current);
    },
    [],
  );

  return {
    settings,
    setSettings,
    loadError,
    send,
    retry,
    updateQueued,
    setModel,
    stop,
    newChat,
    retryStart,
    resume,
    openPast,
  };
}
