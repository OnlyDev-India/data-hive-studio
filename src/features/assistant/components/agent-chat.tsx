import { useEffect, useRef, useState } from "react";
import { ArrowUp, Loader2, MessageSquareText } from "lucide-react";
import type { AiAgentCommand } from "@/shared/api";
import type { AgentTerm, AssistantTurn } from "@/shared/store/assistant";
import { Button, Textarea } from "@/shared/components/ui";
import type { StepActions } from "./assistant-steps";
import { TurnView } from "./assistant-turns";
import { filterCommands, SlashMenu } from "./slash-menu";
import { WaitingCard } from "./waiting-card";

/** An installed agent's chat view (spec 0027 AC-6, AC-7, AC-9): drawn from
 *  the agent's own session log and DH Studio's step events, never from the
 *  screen. Whatever you send is typed into the running CLI. */
export function AgentChat({
  label,
  sessionId,
  turns,
  term,
  actions,
  send,
  slash,
  loadCommands,
  answer,
  openTerminal,
}: {
  label: string;
  sessionId: string | null;
  turns: AssistantTurn[];
  term: AgentTerm;
  actions: StepActions;
  /** Types your text into the CLI; resolves to an error message or null. */
  send: (text: string) => Promise<string | null>;
  /** Types a slash command; resolves to an error message or null. */
  slash: (command: string) => Promise<string | null>;
  loadCommands: () => Promise<AiAgentCommand[]>;
  answer: (allow: boolean) => void;
  openTerminal: () => void;
}) {
  const [draft, setDraft] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [commands, setCommands] = useState<{
    session: string;
    list: AiAgentCommand[];
  } | null>(null);
  const [active, setActive] = useState(0);
  const [menuClosed, setMenuClosed] = useState(false);
  const scrollRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const el = scrollRef.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [turns, term.waiting, term.busy]);

  // Read once per CLI, the first time you type `/`.
  const wantsMenu = draft.startsWith("/");
  useEffect(() => {
    if (!wantsMenu || !sessionId || commands?.session === sessionId) return;
    let cancelled = false;
    void loadCommands().then((list) => {
      if (!cancelled) setCommands({ session: sessionId, list });
    });
    return () => {
      cancelled = true;
    };
  }, [wantsMenu, sessionId, commands?.session, loadCommands]);

  const matches =
    menuClosed || commands?.session !== sessionId
      ? null
      : filterCommands(commands.list, draft);

  async function run(text: string, isSlash: boolean) {
    setDraft("");
    setError(null);
    setMenuClosed(false);
    const err = await (isSlash ? slash(text) : send(text));
    if (err) {
      setDraft(text);
      setError(err);
    }
  }

  function submit() {
    const text = draft.trim();
    if (!text || !sessionId) return;
    if (matches && matches.length > 0) {
      void run(matches[Math.min(active, matches.length - 1)].name, true);
      return;
    }
    void run(text, text.startsWith("/"));
  }

  const last = turns[turns.length - 1];
  const replying = last?.role === "assistant" && !!last.text;
  return (
    <>
      <div
        ref={scrollRef}
        className="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto px-3 py-3"
        data-selectable
      >
        {turns.length === 0 ? (
          <div className="flex flex-1 flex-col items-center justify-center gap-2 py-6 text-center">
            <MessageSquareText className="text-muted-foreground size-6" />
            <p className="text-body text-foreground font-medium">
              Ask {label} about this database
            </p>
            <p className="text-small text-muted-foreground max-w-[32ch]">
              Your messages are typed into {label}. Type / for its commands.
            </p>
          </div>
        ) : (
          turns.map((t) => (
            <TurnView key={t.id} turn={t} working={false} actions={actions} />
          ))
        )}
        {term.waiting && (
          <WaitingCard
            waiting={term.waiting}
            answers={!!term.profile?.answers}
            onAllow={() => answer(true)}
            onDeny={() => answer(false)}
            onOpenTerminal={openTerminal}
          />
        )}
        {term.busy && !term.waiting && (
          <div
            role="status"
            className="text-small text-muted-foreground flex items-center gap-2"
          >
            <Loader2 className="size-3.5 animate-spin" />
            {replying ? "Still working…" : "Working…"}
          </div>
        )}
      </div>

      <form
        className="flex shrink-0 flex-col gap-1.5 border-t p-2"
        onSubmit={(e) => {
          e.preventDefault();
          submit();
        }}
      >
        {matches && (
          <SlashMenu
            items={matches}
            active={Math.min(active, Math.max(matches.length - 1, 0))}
            onHover={setActive}
            onPick={(c) => void run(c.name, true)}
          />
        )}
        <Textarea
          aria-label={`Message ${label}`}
          placeholder={`Message ${label}, or / for commands`}
          className="min-h-[64px] resize-none"
          rows={3}
          value={draft}
          disabled={!sessionId}
          onChange={(e) => {
            setDraft(e.target.value);
            setActive(0);
            setMenuClosed(false);
          }}
          onKeyDown={(e) => {
            if (matches && matches.length > 0) {
              if (e.key === "ArrowDown" || e.key === "ArrowUp") {
                e.preventDefault();
                const n = matches.length;
                setActive((i) => (i + (e.key === "ArrowDown" ? 1 : n - 1)) % n);
                return;
              }
              if (e.key === "Tab") {
                e.preventDefault();
                setDraft(
                  `${matches[Math.min(active, matches.length - 1)].name} `,
                );
                return;
              }
            }
            if (e.key === "Escape" && matches) {
              e.preventDefault();
              setMenuClosed(true);
              return;
            }
            if (
              e.key === "Enter" &&
              !e.shiftKey &&
              !e.nativeEvent.isComposing
            ) {
              e.preventDefault();
              submit();
            }
          }}
        />
        {error && (
          <p role="alert" className="text-small text-destructive">
            {error}
          </p>
        )}
        <div className="flex items-center justify-between gap-2">
          <span className="text-caption text-muted-foreground">
            Enter to send · / for commands
          </span>
          <Button
            type="submit"
            size="sm"
            disabled={!draft.trim() || !sessionId}
          >
            <ArrowUp className="size-3.5" />
            Send
          </Button>
        </div>
      </form>
    </>
  );
}
