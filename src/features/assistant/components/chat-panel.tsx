import { useEffect, useLayoutEffect, useRef, useState } from "react";
import {
  ArrowDown,
  Crosshair,
  Loader2,
  MessageSquarePlus,
  Sparkles,
  X,
} from "lucide-react";
import { Button } from "@/shared/components/ui/button";
import { useStudioStore } from "@/shared/store";
import { useAssistantChat, type ChatItem } from "@/shared/store/assistant-chat";
import { AssistantSetup } from "./assistant-setup";
import { Item, useAnnouncement } from "./chat-items";
import { Composer, type ComposerActions } from "./chat-composer";
import { HistoryButton } from "./chat-history";
import { ExitBanner, SignInCard } from "./chat-lifecycle";
import { OffNote } from "./off-note";
import { AgentSwitcher } from "./agent-switcher";
import { useChatSession } from "../lib/use-chat-session";
import { aiSettingsOf, aiSettingsSave } from "@/shared/api/ai";

/** How close to the bottom still counts as "at the bottom", in px. */
const STICK_PX = 24;

/** A write card or connect card waits for your answer (AC-20). */
export function waitingOnYou(items: ChatItem[]): boolean {
  return items.some(
    (i) =>
      (i.kind === "connect_card" && i.state === "open") ||
      (i.kind === "db_step" && i.step.write?.state === "pending"),
  );
}

/** Retry on the reply at `i`: your message before it goes again. */
function retryFor(
  items: ChatItem[],
  i: number,
  onRetry: (id: string) => void,
): (() => void) | null {
  for (let j = i - 1; j >= 0; j--) {
    const it = items[j];
    if (it.kind === "user") return () => onRetry(it.id);
  }
  return null;
}

export function Messages({
  onRetry,
}: {
  onRetry: (userMessageId: string) => void;
}) {
  const items = useAssistantChat((s) => s.items);
  const announcement = useAnnouncement();
  const status = useAssistantChat((s) => s.status);
  const ref = useRef<HTMLDivElement>(null);
  const [atBottom, setAtBottom] = useState(true);
  const stick = useRef(true);

  // Follows new content only while you are at the bottom (AC-20).
  useLayoutEffect(() => {
    const el = ref.current;
    if (el && stick.current) el.scrollTop = el.scrollHeight;
  }, [items]);

  function onScroll() {
    const el = ref.current;
    if (!el) return;
    const bottom = el.scrollHeight - el.scrollTop - el.clientHeight <= STICK_PX;
    stick.current = bottom;
    setAtBottom(bottom);
  }

  function jump() {
    const el = ref.current;
    if (!el) return;
    stick.current = true;
    setAtBottom(true);
    el.scrollTop = el.scrollHeight;
  }

  const working = status === "working";
  return (
    <div className="relative flex min-h-0 flex-1 flex-col">
      <div
        ref={ref}
        onScroll={onScroll}
        className="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto px-3 py-3"
        role="log"
        aria-label="Assistant conversation"
      >
        {items.length === 0 && (
          <div className="flex flex-1 flex-col items-center justify-center gap-2 px-6 text-center">
            <Sparkles className="text-muted-foreground size-6" />
            <p className="text-body text-foreground font-medium">
              Ask about your databases
            </p>
            <p className="text-small text-muted-foreground max-w-[32ch]">
              It sees your connections and open tabs, and can open the tables it
              talks about.
            </p>
          </div>
        )}
        {items.map((it, i) => (
          <Item
            key={it.id}
            item={it}
            onRetry={it.kind === "reply" ? retryFor(items, i, onRetry) : null}
          />
        ))}
        {working && (
          <div className="text-small text-muted-foreground flex items-center gap-2">
            <Loader2 className="size-3.5 motion-safe:animate-spin" />
            {waitingOnYou(items) ? "Waiting for you" : "Working…"}
          </div>
        )}
      </div>
      <p className="sr-only" role="status" aria-live="polite">
        {announcement}
      </p>
      {!atBottom && (
        <Button
          variant="outline"
          size="sm"
          className="rounded-pill absolute bottom-2 left-1/2 -translate-x-1/2 shadow-sm"
          onClick={jump}
        >
          <ArrowDown className="size-3.5" />
          Jump to latest
        </Button>
      )}
    </div>
  );
}

/** The app wide assistant (spec 0029): one chat for the whole app in the
 *  docked right panel. Off until you turn it on: the setup view shows
 *  first and nothing starts before (AC-2). */
export function ChatPanel() {
  const open = useStudioStore((s) => s.assistantOpen);
  const setOpen = useStudioStore((s) => s.setAssistantOpen);
  const {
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
  } = useChatSession(open);
  const actions: ComposerActions = {
    send,
    stop,
    newChat: () => void newChat(),
    setModel: (m) => void setModel(m),
    updateQueued,
  };
  const status = useAssistantChat((s) => s.status);
  const error = useAssistantChat((s) => s.error);
  const sessionId = useAssistantChat((s) => s.sessionId);
  const provider = settings?.providers.find(
    (p) => p.id === settings.default_provider_id,
  );
  const follow = useAssistantChat((s) => s.follow);
  const items = useAssistantChat((s) => s.items);
  const openSettings = useStudioStore((s) => s.setSettingsOpen);
  // No switch while a reply runs or a card waits for you (spec 0031 AC-13).
  const busy =
    status === "starting" ||
    status === "signing_in" ||
    status === "working" ||
    waitingOnYou(items);

  /** Saves the pick as the default, then starts a new chat on it; the old
   *  chat stays in that provider's History (spec 0031 AC-12, AC-14). */
  async function switchTo(providerId: string) {
    if (!settings || busy || providerId === settings.default_provider_id)
      return;
    try {
      setSettings(
        await aiSettingsSave({
          ...aiSettingsOf(settings),
          default_provider_id: providerId,
        }),
      );
    } catch (e) {
      useAssistantChat
        .getState()
        .unsent(e instanceof Error ? e.message : String(e));
      return;
    }
    await newChat();
  }
  const canListHistory = useAssistantChat((s) => s.supports?.history ?? false);

  // Follow is remembered in the AI settings (AC-11).
  async function toggleFollow() {
    if (!settings) return;
    const next = !follow;
    useAssistantChat.getState().setFollow(next);
    try {
      setSettings(
        await aiSettingsSave({ ...aiSettingsOf(settings), follow_agent: next }),
      );
    } catch {
      useAssistantChat.getState().setFollow(!next);
    }
  }

  // Focus the composer when the panel opens.
  const root = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (open) root.current?.querySelector("textarea")?.focus();
  }, [open]);

  return (
    <div ref={root} className="flex h-full w-full min-w-0 flex-col">
      <div className="flex h-9 shrink-0 items-center gap-1 border-b px-2">
        <Sparkles className="text-muted-foreground size-3.5" />
        <span className="text-small text-foreground font-medium">
          Assistant
        </span>
        {settings?.enabled && settings.providers.length > 0 && (
          <AgentSwitcher
            settings={settings}
            busy={busy}
            onPick={(id) => void switchTo(id)}
            onManage={() => openSettings(true, "ai")}
          />
        )}
        <div className="flex-1" />
        {settings?.enabled && (
          <Button
            variant="ghost"
            size="iconXs"
            aria-label="Follow the agent"
            aria-pressed={follow}
            title={
              follow
                ? "Follow is on: the view moves to what the agent opens"
                : "Follow is off: what the agent opens stays in the background"
            }
            className={follow ? "text-foreground bg-muted" : undefined}
            onClick={() => void toggleFollow()}
          >
            <Crosshair className="size-3.5" />
          </Button>
        )}
        {settings?.enabled && provider && canListHistory && (
          <HistoryButton providerId={provider.id} onPick={openPast} />
        )}
        {settings?.enabled && (
          <Button
            variant="ghost"
            size="iconXs"
            aria-label="New chat"
            title="New chat"
            disabled={status === "starting"}
            onClick={() => void newChat()}
          >
            <MessageSquarePlus className="size-3.5" />
          </Button>
        )}
        <Button
          variant="ghost"
          size="iconXs"
          aria-label="Close assistant"
          title="Close assistant"
          onClick={() => setOpen(false)}
        >
          <X className="size-3.5" />
        </Button>
      </div>

      {loadError ? (
        <p role="alert" className="text-small text-destructive p-3">
          {loadError}
        </p>
      ) : !settings ? (
        <div className="text-muted-foreground flex flex-1 items-center justify-center">
          <Loader2 className="size-4 motion-safe:animate-spin" />
        </div>
      ) : !settings.enabled ? (
        <div className="min-h-0 flex-1 overflow-y-auto">
          <AssistantSetup settings={settings} onDone={setSettings} />
        </div>
      ) : (
        <>
          {error && !sessionId && (
            <div
              role="alert"
              className="text-small border-destructive/40 bg-destructive/5 text-destructive rounded-control m-2 flex flex-col gap-2 border p-2"
            >
              <span>{error}</span>
              <Button
                size="sm"
                variant="outline"
                className="self-start"
                onClick={retryStart}
              >
                Try again
              </Button>
            </div>
          )}
          <Messages onRetry={retry} />
          {status === "signing_in" && <SignInCard onRetry={resume} />}
          <ExitBanner onResume={resume} onNewChat={() => void newChat()} />
          <OffNote />
          <Composer actions={actions} />
        </>
      )}
    </div>
  );
}
