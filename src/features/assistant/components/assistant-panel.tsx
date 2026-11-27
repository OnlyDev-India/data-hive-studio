import { useEffect, useRef, useState } from "react";
import {
  ArrowUp,
  CircleSlash,
  Loader2,
  MessageSquareText,
  RotateCcw,
  Sparkles,
  Square,
  X,
} from "lucide-react";
import {
  AI_ACCESS_LABELS,
  aiProviderReady,
  aiSettingsGet,
  aiViewSet,
  type AiAgentAction,
  type AiAgentView,
  type AiSettingsView,
} from "@/shared/api";
import { useAssistantStore } from "@/shared/store/assistant";
import type { AssistantPanelProps } from "@/shared/components/assistant-slot";
import { Button, Textarea } from "@/shared/components/ui";
import {
  AGENT_BUSY_MESSAGE,
  assistantErrorMessage,
  SETUP_CODES,
  useAssistantSession,
} from "../lib/use-assistant-session";
import { useStepActions } from "../lib/use-step-actions";
import { AccessPicker, useConnectionAccess } from "./access-picker";
import { AgentChat } from "./agent-chat";
import { AgentHeader } from "./agent-header";
import { AgentNote } from "./agent-note";
import { AgentTerminal } from "./agent-terminal";
import { StepRow } from "./assistant-steps";
import { AssistantAuth } from "./assistant-auth";
import { AssistantSetup } from "./assistant-setup";
import { ProviderPicker } from "./provider-picker";
import { TurnView } from "./assistant-turns";

const EXAMPLES = [
  "Which tables reference users?",
  "Write a query for the ten newest orders with their customer names",
  "Explain the query in the editor",
];

/** The provider answering in this tab: its pick, else the default. */
function activeProvider(s: AiSettingsView | null, picked: string | null) {
  const id =
    picked && s?.providers.some((p) => p.id === picked)
      ? picked
      : s?.default_provider_id;
  return s?.providers.find((p) => p.id === id);
}

function formatTokens(n: number): string {
  return n >= 1000 ? `${(n / 1000).toFixed(1)}k` : String(n);
}

/** The assistant's side panel for one editor tab (spec 0026). */
export function AssistantPanel({
  tabKey,
  connId,
  database,
  schema,
  getEditorContext,
  onClose,
}: AssistantPanelProps) {
  const [settings, setSettings] = useState<AiSettingsView | null>(null);
  const [loaded, setLoaded] = useState(false);
  const [force_setup, setForceSetup] = useState(false);
  const [draft, setDraft] = useState("");
  // Rust resolves which saved entry sets this connection's level (spec 0030).
  const { access, reload: reloadAccess } = useConnectionAccess(connId);
  const {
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
  } = useAssistantSession({
    tabKey,
    connId,
    database,
    schema,
  });
  const { actions, dialogs } = useStepActions({
    tabKey,
    connId,
    database,
    schema,
  });
  const scrollRef = useRef<HTMLDivElement>(null);

  // A local file read in Rust; no network.
  useEffect(() => {
    let cancelled = false;
    void aiSettingsGet()
      .then((s) => {
        if (!cancelled) setSettings(s);
      })
      .catch(() => {})
      .finally(() => {
        if (!cancelled) setLoaded(true);
      });
    return () => {
      cancelled = true;
    };
  }, []);

  const turns = conversation.turns;
  useEffect(() => {
    const el = scrollRef.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [turns]);

  const provider = activeProvider(settings, conversation.provider_id);
  // Ready when on, with a provider that can answer: an installed agent, or
  // an API provider with its key.
  const ready =
    !!settings?.enabled && aiProviderReady(settings, provider) && !force_setup;
  const choices = settings
    ? settings.providers.filter((p) => aiProviderReady(settings, p))
    : [];

  async function submit(text: string) {
    const t = text.trim();
    if (!t || conversation.working) return;
    setDraft("");
    const code = await send(t, "chat", getEditorContext());
    if (code && SETUP_CODES.has(code)) {
      setDraft(t);
      setForceSetup(true);
    } else if (code === "access_off") {
      setDraft(t);
      reloadAccess();
    }
  }

  // Rust ended the connection's sessions when the level changed: drop the
  // stale id so the next question starts under the new level.
  function accessChanged() {
    reloadAccess();
    const store = useAssistantStore.getState();
    if (!store.conversations[tabKey]?.session_id) return;
    store.patchConversation(tabKey, (c) => ({
      ...c,
      session_id: null,
      bound_to: null,
      working: false,
    }));
    store.pushTurn(
      tabKey,
      "note",
      "AI access changed. The next question starts fresh.",
    );
  }

  const off = access?.level === "off";
  // An installed agent runs as its real CLI in a terminal (spec 0027).
  const terminal = provider?.kind === "agent";

  const last = turns[turns.length - 1];
  // DH Studio's own tool calls in the terminal view, so a write card shows
  // while the CLI waits on it.
  const toolSteps = terminal
    ? turns
        .filter((t) => t.role === "assistant")
        .flatMap((t) => t.steps)
        .filter((s) => !s.agent)
    : [];

  // An installed agent shows its terminal until its log is found, then the
  // view picked here, else the one remembered for it (spec 0027 AC-10).
  const term = conversation.term;
  const remembered: AiAgentView =
    (provider && settings?.agent_views?.[provider.id]) || "chat";
  const chatView =
    terminal &&
    !!term.profile?.chat &&
    !!conversation.session_id &&
    term.log_attached &&
    !conversation.exited &&
    (term.view ?? remembered) === "chat";

  function pickView(view: AiAgentView) {
    setView(view);
    const id = provider?.id;
    if (!id) return;
    void aiViewSet(id, view).catch(() => {});
    setSettings((s) =>
      s ? { ...s, agent_views: { ...s.agent_views, [id]: view } } : s,
    );
  }

  /** Runs a header, menu or card action. A command that opens one of the
   *  CLI's own screens shows the terminal (not remembered). */
  async function act(action: AiAgentAction): Promise<string | null> {
    const r = await agentAction(action);
    if ("error" in r) return assistantErrorMessage(r.error);
    if (r.opens_screen) setView("terminal");
    return null;
  }

  async function sendAgentText(text: string): Promise<string | null> {
    const code = await sendToAgent(text, "chat");
    if (!code) return null;
    return code === "busy" ? AGENT_BUSY_MESSAGE : assistantErrorMessage(code);
  }
  return (
    <div className="bg-background flex h-full min-h-0 flex-col">
      {dialogs}
      <div className="flex h-9 shrink-0 items-center gap-2 border-b px-3">
        <Sparkles className="text-primary size-4 shrink-0" />
        <div className="flex min-w-0 flex-1 items-baseline gap-2">
          <span className="text-body text-foreground font-medium">
            Assistant
          </span>
          {ready && provider && choices.length > 1 ? (
            <ProviderPicker
              providers={choices}
              active={provider}
              disabled={conversation.working}
              onPick={(p) => switchProvider(p.id, p.label)}
            />
          ) : (
            ready &&
            provider &&
            (provider.kind === "agent" || provider.model) && (
              <span className="text-caption text-muted-foreground truncate">
                {provider.kind === "agent" ? provider.label : provider.model}
              </span>
            )
          )}
        </div>
        {conversation.usage && (
          <span
            className="text-caption text-muted-foreground shrink-0 tabular-nums"
            title="Tokens in and out in this conversation"
          >
            {formatTokens(conversation.usage.input_tokens)} in ·{" "}
            {formatTokens(conversation.usage.output_tokens)} out
          </span>
        )}
        {ready && access && (
          <AccessPicker access={access} onChanged={accessChanged} />
        )}
        {ready && !terminal && turns.length > 0 && (
          <Button
            variant="ghost"
            size="iconXs"
            aria-label="Clear conversation"
            title="Clear conversation"
            disabled={conversation.working}
            onClick={clear}
          >
            <RotateCcw className="size-3.5" />
          </Button>
        )}
        <Button
          variant="ghost"
          size="iconXs"
          aria-label="Close assistant"
          title="Close assistant"
          onClick={onClose}
        >
          <X className="size-3.5" />
        </Button>
      </div>

      {!loaded ? (
        <div className="text-muted-foreground flex flex-1 items-center justify-center">
          <Loader2 className="size-4 animate-spin" />
        </div>
      ) : !ready ? (
        <div className="min-h-0 flex-1 overflow-y-auto">
          <AssistantSetup
            settings={settings}
            onDone={(next) => {
              setSettings(next);
              setForceSetup(false);
            }}
          />
        </div>
      ) : off ? (
        <div className="flex flex-1 flex-col items-center justify-center gap-2 px-6 text-center">
          <CircleSlash className="text-muted-foreground size-6" />
          <p className="text-body text-foreground font-medium">
            AI access is {AI_ACCESS_LABELS.off} for this connection
          </p>
          <p className="text-small text-muted-foreground max-w-[34ch]">
            Nothing from this connection is sent.{" "}
            {access?.saved
              ? "To use the assistant here, pick Schema only or Schema and results in the access menu at the top of this panel."
              : "This connection isn't saved, so it can't change its level."}
          </p>
        </div>
      ) : terminal && provider ? (
        <>
          <AgentHeader
            term={term}
            live={!!conversation.session_id}
            view={chatView ? "chat" : "terminal"}
            onAction={(a) => void act(a)}
            onView={pickView}
          />
          <AgentNote label={provider.label} />
          {chatView ? (
            <AgentChat
              label={provider.label}
              sessionId={conversation.session_id}
              turns={turns}
              term={term}
              actions={actions}
              send={sendAgentText}
              slash={(command) => act({ type: "slash", command })}
              loadCommands={agentCommands}
              answer={(allow) => void act({ type: allow ? "allow" : "deny" })}
              openTerminal={() => setView("terminal")}
            />
          ) : (
            <>
              {toolSteps.length > 0 && (
                <div
                  className="flex max-h-[40%] shrink-0 flex-col gap-1 overflow-y-auto border-b px-3 py-2"
                  aria-label="DH Studio tool calls"
                  data-selectable
                >
                  {toolSteps.slice(-20).map((step) => (
                    <StepRow key={step.call_id} step={step} actions={actions} />
                  ))}
                </div>
              )}
              <AgentTerminal
                key={provider.id}
                tabKey={tabKey}
                label={provider.label}
                start={startAgent}
              />
            </>
          )}
        </>
      ) : (
        <>
          <div
            ref={scrollRef}
            className="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto px-3 py-3"
            data-selectable
          >
            {turns.length === 0 ? (
              <div className="flex flex-1 flex-col justify-center gap-4 py-6">
                <div className="flex flex-col items-center gap-2 text-center">
                  <MessageSquareText className="text-muted-foreground size-6" />
                  <p className="text-body text-foreground font-medium">
                    Ask about this database
                  </p>
                  <p className="text-small text-muted-foreground max-w-[30ch]">
                    It looks up the schema, then suggests a query in the editor
                    for you to accept.
                  </p>
                </div>
                <div className="flex flex-col gap-1.5">
                  {EXAMPLES.map((ex) => (
                    <button
                      key={ex}
                      type="button"
                      onClick={() => void submit(ex)}
                      className="hover:bg-accent text-small text-foreground rounded-control border px-3 py-2 text-left"
                    >
                      {ex}
                    </button>
                  ))}
                </div>
              </div>
            ) : (
              turns.map((t) => (
                <TurnView
                  key={t.id}
                  turn={t}
                  working={conversation.working && t === last}
                  actions={actions}
                />
              ))
            )}
            {conversation.agent?.state === "needs_auth" &&
              conversation.agent.auth && (
                <AssistantAuth
                  label={provider?.label ?? "the agent"}
                  auth={conversation.agent.auth}
                  onAuthenticate={authenticate}
                />
              )}
            {conversation.working &&
              last?.role === "user" &&
              conversation.agent?.state !== "needs_auth" && (
                <div className="text-small text-muted-foreground flex items-center gap-2">
                  <Loader2 className="size-3.5 animate-spin" />
                  {conversation.agent?.state === "starting"
                    ? `Starting ${provider?.label ?? "the agent"}… The first start downloads its adapter and can take a minute.`
                    : "Thinking…"}
                </div>
              )}
          </div>

          <form
            className="shrink-0 border-t p-2"
            onSubmit={(e) => {
              e.preventDefault();
              void submit(draft);
            }}
          >
            <Textarea
              aria-label="Ask the assistant"
              placeholder="Ask for a query, or about your schema…"
              className="min-h-[64px] resize-none"
              rows={3}
              value={draft}
              onChange={(e) => setDraft(e.target.value)}
              onKeyDown={(e) => {
                if (
                  e.key === "Enter" &&
                  !e.shiftKey &&
                  !e.nativeEvent.isComposing
                ) {
                  e.preventDefault();
                  void submit(draft);
                }
              }}
            />
            <div className="mt-1.5 flex items-center justify-between gap-2">
              <span className="text-caption text-muted-foreground">
                Enter to send · Shift+Enter for a new line
              </span>
              {conversation.working ? (
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  onClick={stop}
                >
                  <Square className="size-3" />
                  Stop
                </Button>
              ) : (
                <Button type="submit" size="sm" disabled={!draft.trim()}>
                  <ArrowUp className="size-3.5" />
                  Send
                </Button>
              )}
            </div>
          </form>
        </>
      )}
    </div>
  );
}
