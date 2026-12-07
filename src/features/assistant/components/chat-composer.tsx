import {
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type ReactElement,
} from "react";
import {
  ArrowUp,
  AtSign,
  Check,
  ChevronDown,
  Database,
  Pencil,
  Send,
  Square,
  Trash2,
  X,
} from "lucide-react";
import { Button } from "@/shared/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuTrigger,
} from "@/shared/components/ui/dropdown-menu";
import {
  Command,
  CommandEmpty,
  CommandInput,
  CommandItem,
  CommandList,
} from "@/shared/components/ui/command";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/shared/components/ui/popover";
import { cn } from "@/shared/lib/utils";
import type {
  AiChatUsage,
  AiModel,
  AiOutgoing,
  AiQueued,
} from "@/shared/api/ai";
import { useAssistantChat } from "@/shared/store/assistant-chat";
import {
  SLASH_ACTIONS,
  editorAction,
  loadMentionObjects,
  parseSlash,
  sameChip,
  type MentionObject,
} from "../lib/composer";

/** The composer grows to this many lines, then scrolls (AC-22). */
const MAX_LINES = 10;
/** The `@` menu shows at most this many objects while filtering. */
const MENTION_LIMIT = 50;

export interface ComposerActions {
  send: (out: AiOutgoing) => Promise<boolean>;
  stop: () => void;
  newChat: () => void;
  setModel: (model: string) => void;
  updateQueued: (
    id: string,
    change: { text?: string; remove?: boolean; sendNow?: boolean },
  ) => void;
}

/** The `@` token right before the caret, if any. */
function mentionAt(text: string, caret: number) {
  const m = /(^|\s)@([^\s@]*)$/.exec(text.slice(0, caret));
  return m ? { start: caret - m[2].length - 1, query: m[2] } : null;
}

export function QueueStrip({
  items,
  paused,
  update,
}: {
  items: AiQueued[];
  paused: boolean;
  update: ComposerActions["updateQueued"];
}) {
  const [editing, setEditing] = useState<string | null>(null);
  const [text, setText] = useState("");
  if (items.length === 0) return null;
  return (
    <div
      className="mx-2 mb-1 flex flex-col gap-1"
      role="list"
      aria-label="Queued messages"
    >
      <p className="text-caption text-muted-foreground px-1">
        {paused
          ? "Queue paused. Send each one when you are ready."
          : `Sends when the agent finishes (${items.length} waiting)`}
      </p>
      {items.map((q) => (
        <div
          key={q.id}
          role="listitem"
          className="bg-muted/60 rounded-control text-small flex items-center gap-1 px-2 py-1"
        >
          {editing === q.id ? (
            <form
              className="flex min-w-0 flex-1 items-center gap-1"
              onSubmit={(e) => {
                e.preventDefault();
                if (text.trim()) update(q.id, { text });
                setEditing(null);
              }}
            >
              <input
                autoFocus
                aria-label="Edit queued message"
                value={text}
                onChange={(e) => setText(e.target.value)}
                onKeyDown={(e) => e.key === "Escape" && setEditing(null)}
                className="text-small min-w-0 flex-1 bg-transparent outline-none"
              />
              <Button type="submit" size="sm" variant="ghost">
                Save
              </Button>
            </form>
          ) : (
            <span className="text-foreground min-w-0 flex-1 truncate">
              {q.label && (
                <span className="text-muted-foreground">{q.label} · </span>
              )}
              {q.text || "(no text)"}
            </span>
          )}
          {editing !== q.id && (
            <>
              {paused && (
                <Button
                  size="sm"
                  variant="ghost"
                  onClick={() => update(q.id, { sendNow: true })}
                >
                  <Send className="size-3" />
                  Send now
                </Button>
              )}
              <Button
                size="iconXs"
                variant="ghost"
                aria-label="Edit queued message"
                title="Edit"
                onClick={() => {
                  setText(q.text);
                  setEditing(q.id);
                }}
              >
                <Pencil className="size-3" />
              </Button>
              <Button
                size="iconXs"
                variant="ghost"
                aria-label="Remove queued message"
                title="Remove"
                onClick={() => update(q.id, { remove: true })}
              >
                <Trash2 className="size-3" />
              </Button>
            </>
          )}
        </div>
      ))}
    </div>
  );
}

/** Past this many models the menu opens with a search box (spec 0031 AC-15). */
export const MODEL_SEARCH_MIN = 8;

/** Case insensitive, anywhere in the label or the id (spec 0031 AC-15). */
export function matchModels(models: AiModel[], query: string): AiModel[] {
  const q = query.trim().toLowerCase();
  if (!q) return models;
  return models.filter(
    (m) => m.label.toLowerCase().includes(q) || m.id.toLowerCase().includes(q),
  );
}

export function ModelPicker({
  onPick,
  disabled,
}: {
  onPick: (model: string) => void;
  disabled: boolean;
}) {
  const models = useAssistantChat((s) => s.models);
  const current = useAssistantChat((s) => s.currentModel);
  const label =
    models.find((m) => m.id === current)?.label ?? current ?? "Agent default";
  if (models.length === 0) {
    return (
      <Button
        type="button"
        size="sm"
        variant="ghost"
        disabled
        title="This agent reports no models"
      >
        Agent default
      </Button>
    );
  }
  const trigger = (
    <Button
      type="button"
      size="sm"
      variant="ghost"
      disabled={disabled}
      aria-label={`Model: ${label}`}
      className="text-muted-foreground text-caption h-6 max-w-[10rem] gap-1 px-1.5"
    >
      <span className="truncate">{label}</span>
      <ChevronDown className="size-3 shrink-0" />
    </Button>
  );
  if (models.length > MODEL_SEARCH_MIN) {
    return (
      <ModelSearch
        trigger={trigger}
        models={models}
        current={current}
        onPick={onPick}
      />
    );
  }
  return (
    <DropdownMenu>
      <DropdownMenuTrigger render={trigger} />
      <DropdownMenuContent align="start" side="top">
        <DropdownMenuRadioGroup value={current ?? ""} onValueChange={onPick}>
          {models.map((m) => (
            <DropdownMenuRadioItem key={m.id} value={m.id}>
              {m.label}
            </DropdownMenuRadioItem>
          ))}
        </DropdownMenuRadioGroup>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

/** The long list: a focused search box, Up and Down through the matches,
 *  Enter picks, Esc closes. The text clears on each open (AC-15, AC-16). */
function ModelSearch({
  trigger,
  models,
  current,
  onPick,
}: {
  trigger: ReactElement;
  models: AiModel[];
  current: string | null;
  onPick: (model: string) => void;
}) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const shown = matchModels(models, query);
  return (
    <Popover
      open={open}
      onOpenChange={(o) => {
        setOpen(o);
        if (o) setQuery("");
      }}
    >
      <PopoverTrigger render={trigger} />
      <PopoverContent align="start" side="top" className="w-64 p-0">
        <Command
          shouldFilter={false}
          loop
          defaultValue={current ?? undefined}
          label="Find a model"
        >
          <CommandInput
            placeholder="Find a model…"
            autoFocus
            value={query}
            onValueChange={setQuery}
          />
          <CommandList>
            <CommandEmpty>No models match</CommandEmpty>
            {shown.map((m) => (
              <CommandItem
                key={m.id}
                value={m.id}
                onSelect={() => {
                  setOpen(false);
                  onPick(m.id);
                }}
              >
                <Check
                  aria-hidden
                  className={cn("size-3.5", m.id !== current && "invisible")}
                />
                <span className="truncate">{m.label}</span>
              </CommandItem>
            ))}
          </CommandList>
        </Command>
      </PopoverContent>
    </Popover>
  );
}

function tokens(n: number): string {
  return n >= 1000 ? `${Math.round(n / 100) / 10}k` : String(n);
}

/** A small ring for how full the context window is (AC-27). Hidden when
 *  the agent reports no usage. */
export function ContextMeter({ usage }: { usage: AiChatUsage | null }) {
  if (!usage) return null;
  const share = usage.window ? Math.min(1, usage.used / usage.window) : null;
  const r = 6;
  const c = 2 * Math.PI * r;
  const title = [
    usage.window
      ? `${tokens(usage.used)} of ${tokens(usage.window)} tokens used`
      : `${tokens(usage.used)} tokens used`,
    usage.cost != null ? `$${usage.cost.toFixed(4)}` : null,
  ]
    .filter(Boolean)
    .join(" · ");
  return (
    <span
      role="img"
      aria-label={`Context: ${title}`}
      title={title}
      className="text-muted-foreground inline-flex size-6 items-center justify-center"
    >
      <svg viewBox="0 0 16 16" className="size-4 -rotate-90" aria-hidden>
        <circle
          cx="8"
          cy="8"
          r={r}
          fill="none"
          stroke="currentColor"
          strokeOpacity={0.25}
          strokeWidth={2}
        />
        {share !== null && (
          <circle
            cx="8"
            cy="8"
            r={r}
            fill="none"
            stroke="currentColor"
            strokeWidth={2}
            strokeDasharray={`${share * c} ${c}`}
            className={share > 0.85 ? "text-warning" : "text-foreground"}
          />
        )}
      </svg>
    </span>
  );
}

type MenuItem =
  | { kind: "slash"; id: string; label: string; hint: string; name: string }
  | { kind: "object"; id: string; obj: MentionObject };

/** The `/` or `@` menu above the composer, a listbox the textarea drives
 *  with the arrow keys (AC-24, AC-25, AC-38). */
function Menu({
  id,
  items,
  active,
  onPick,
  empty,
}: {
  id: string;
  items: MenuItem[];
  active: number;
  onPick: (i: number) => void;
  empty: string;
}) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    ref.current
      ?.querySelector(`[data-index="${active}"]`)
      ?.scrollIntoView({ block: "nearest" });
  }, [active]);
  return (
    <div
      ref={ref}
      id={id}
      role="listbox"
      className="bg-popover text-popover-foreground rounded-surface absolute right-0 bottom-full left-0 mb-1 max-h-64 overflow-y-auto border p-1 shadow-md"
    >
      {items.length === 0 && (
        <p className="text-small text-muted-foreground px-2 py-1.5">{empty}</p>
      )}
      {items.map((it, i) => {
        const prev = items[i - 1];
        const head =
          it.kind === "object" &&
          (prev?.kind !== "object" || prev.obj.connection !== it.obj.connection)
            ? it.obj.connection
            : null;
        return (
          <div key={it.id}>
            {head && (
              <p className="text-caption text-muted-foreground px-2 pt-1.5 pb-0.5">
                {head}
              </p>
            )}
            <div
              id={`${id}-${i}`}
              data-index={i}
              role="option"
              aria-selected={i === active}
              onMouseDown={(e) => {
                e.preventDefault();
                onPick(i);
              }}
              className={cn(
                "text-small rounded-control flex cursor-pointer items-center gap-2 px-2 py-1",
                i === active && "bg-accent text-accent-foreground",
              )}
            >
              {it.kind === "slash" ? (
                <>
                  <span className="font-mono">/{it.name}</span>
                  <span className="text-muted-foreground truncate">
                    {it.hint}
                  </span>
                </>
              ) : (
                <>
                  <Database className="text-muted-foreground size-3 shrink-0" />
                  <span className="truncate">{it.obj.chip.name}</span>
                  <span className="text-caption text-muted-foreground ml-auto shrink-0">
                    {it.obj.chip.kind}
                  </span>
                </>
              )}
            </div>
          </div>
        );
      })}
    </div>
  );
}

/** The chat's composer (AC-22): one rounded card with the chips, the text,
 *  and a bottom row with the model picker, `@`, the context meter and one
 *  Send or Stop button. */
export function Composer({ actions }: { actions: ComposerActions }) {
  const draft = useAssistantChat((s) => s.draft);
  const setDraft = useAssistantChat((s) => s.setDraft);
  const chips = useAssistantChat((s) => s.chips);
  const setChips = useAssistantChat((s) => s.setChips);
  const status = useAssistantChat((s) => s.status);
  const usage = useAssistantChat((s) => s.usage);
  const queue = useAssistantChat((s) => s.queue);
  const paused = useAssistantChat((s) => s.queuePaused);
  const ref = useRef<HTMLTextAreaElement>(null);
  const menuId = useId();
  const [caret, setCaret] = useState(0);
  const [active, setActive] = useState(0);
  const [closed, setClosed] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [objects, setObjects] = useState<MentionObject[] | null>(null);
  const working = status === "working";
  const disabledReason =
    status === "starting"
      ? "The agent is starting…"
      : status === "signing_in"
        ? "Sign the agent in, then Retry."
        : status === "exited" || status === "stopped" || status === "none"
          ? "Start a new chat to continue."
          : null;

  // Grows with its text up to MAX_LINES, then scrolls.
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.style.height = "auto";
    const line = parseFloat(getComputedStyle(el).lineHeight) || 20;
    el.style.height = `${Math.min(el.scrollHeight, line * MAX_LINES + 16)}px`;
  }, [draft]);

  const slash =
    !closed && /^\/\S*$/.test(draft) ? draft.slice(1).toLowerCase() : null;
  const mention = !closed && slash === null ? mentionAt(draft, caret) : null;

  // The `@` menu loads the objects once per opening.
  const mentionOpen = mention !== null;
  useEffect(() => {
    if (!mentionOpen) return;
    let live = true;
    void loadMentionObjects().then((list) => live && setObjects(list));
    return () => {
      live = false;
      setObjects(null);
    };
  }, [mentionOpen]);

  const items: MenuItem[] =
    slash !== null
      ? SLASH_ACTIONS.filter((a) => a.name.startsWith(slash)).map((a) => ({
          kind: "slash" as const,
          ...a,
        }))
      : mention && objects
        ? objects
            .filter(
              (o) =>
                o.chip.name
                  .toLowerCase()
                  .includes(mention.query.toLowerCase()) &&
                !chips.some((c) => sameChip(c, o.chip)),
            )
            .slice(0, MENTION_LIMIT)
            .map((obj) => ({
              kind: "object" as const,
              id: `${obj.chip.conn_id}:${obj.chip.schema ?? ""}:${obj.chip.name}`,
              obj,
            }))
        : [];
  const menuOpen = slash !== null || mention !== null;
  const activeIndex = Math.min(active, Math.max(0, items.length - 1));

  function edit(next: string, nextCaret = next.length) {
    setDraft(next);
    setCaret(nextCaret);
    setActive(0);
    setClosed(false);
    setError(null);
  }

  function focusAt(pos: number) {
    requestAnimationFrame(() => {
      const el = ref.current;
      if (!el) return;
      el.focus();
      el.setSelectionRange(pos, pos);
    });
  }

  function pick(i: number) {
    const it = items[i];
    if (!it) return;
    if (it.kind === "slash") {
      const next = `/${it.name} `;
      edit(next);
      setClosed(true);
      focusAt(next.length);
      return;
    }
    if (!mention) return;
    setChips([...chips, it.obj.chip]);
    const next = draft.slice(0, mention.start) + draft.slice(caret);
    edit(next, mention.start);
    focusAt(mention.start);
  }

  async function submit() {
    if (disabledReason) return;
    const parsed = parseSlash(draft);
    let out: AiOutgoing;
    if (parsed) {
      if (!parsed.action) {
        setError(`No action named /${parsed.name}`);
        return;
      }
      if (parsed.action === "new") {
        edit("");
        setChips([]);
        actions.newChat();
        return;
      }
      const built = editorAction(parsed.action, parsed.rest);
      if (!built.ok) {
        setError(built.error);
        return;
      }
      out = built.out;
    } else {
      if (!draft.trim()) return;
      out = { text: draft };
    }
    if (chips.length) out = { ...out, chips };
    const keepDraft = draft;
    const keepChips = chips;
    edit("");
    setChips([]);
    const ok = await actions.send(out);
    if (!ok) {
      edit(keepDraft);
      setChips(keepChips);
    }
  }

  function onKeyDown(e: React.KeyboardEvent<HTMLTextAreaElement>) {
    if (e.nativeEvent.isComposing) return;
    if (menuOpen) {
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        const n = items.length || 1;
        setActive((activeIndex + (e.key === "ArrowDown" ? 1 : n - 1)) % n);
        return;
      }
      if ((e.key === "Enter" || e.key === "Tab") && items.length > 0) {
        // A slash action typed out in full sends; anything else picks.
        const exact =
          slash !== null &&
          items[activeIndex]?.kind === "slash" &&
          (items[activeIndex] as { name: string }).name === slash;
        if (!(exact && e.key === "Enter")) {
          e.preventDefault();
          pick(activeIndex);
          return;
        }
      }
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        setClosed(true);
        return;
      }
    }
    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      void submit();
    }
  }

  const canSend = !disabledReason && !!draft.trim();
  return (
    <div className="shrink-0">
      <QueueStrip items={queue} paused={paused} update={actions.updateQueued} />
      <form
        className="relative px-2 pb-2"
        onSubmit={(e) => {
          e.preventDefault();
          void submit();
        }}
      >
        {menuOpen && (
          <Menu
            id={menuId}
            items={items}
            active={activeIndex}
            onPick={pick}
            empty={
              slash !== null
                ? `No action named /${slash}`
                : objects === null
                  ? "Loading objects…"
                  : "No tables or collections match"
            }
          />
        )}
        <div className="bg-background rounded-surface focus-within:ring-ring/40 flex flex-col gap-1 border p-2 focus-within:ring-2">
          {chips.length > 0 && (
            <ul className="flex flex-wrap gap-1" aria-label="Attached objects">
              {chips.map((c) => (
                <li
                  key={`${c.conn_id}:${c.schema ?? ""}:${c.name}`}
                  className="bg-muted text-caption text-foreground rounded-pill flex items-center gap-1 py-0.5 pr-0.5 pl-2"
                >
                  <AtSign className="text-muted-foreground size-3" />
                  {c.name}
                  <button
                    type="button"
                    aria-label={`Remove ${c.name}`}
                    onClick={() => setChips(chips.filter((x) => x !== c))}
                    className="text-muted-foreground hover:text-foreground rounded-pill p-0.5"
                  >
                    <X className="size-3" />
                  </button>
                </li>
              ))}
            </ul>
          )}
          <textarea
            ref={ref}
            role="combobox"
            aria-label="Message the assistant"
            aria-expanded={menuOpen}
            aria-controls={menuOpen ? menuId : undefined}
            aria-autocomplete="list"
            aria-activedescendant={
              menuOpen && items.length ? `${menuId}-${activeIndex}` : undefined
            }
            aria-invalid={!!error}
            aria-describedby={error ? `${menuId}-error` : undefined}
            placeholder={
              disabledReason ??
              "Ask about your data. / for actions, @ for tables"
            }
            disabled={!!disabledReason}
            rows={1}
            value={draft}
            onChange={(e) => edit(e.target.value, e.target.selectionStart)}
            onSelect={(e) => setCaret(e.currentTarget.selectionStart)}
            onKeyDown={onKeyDown}
            onBlur={() => setClosed(true)}
            onFocus={() => setClosed(false)}
            className="text-body placeholder:text-muted-foreground max-h-none w-full resize-none bg-transparent px-1 outline-none disabled:cursor-not-allowed"
          />
          {error && (
            <p
              id={`${menuId}-error`}
              role="alert"
              className="text-caption text-destructive px-1"
            >
              {error}
            </p>
          )}
          <div className="flex items-center gap-1">
            <ModelPicker
              onPick={actions.setModel}
              disabled={!!disabledReason}
            />
            <Button
              type="button"
              size="iconXs"
              variant="ghost"
              aria-label="Attach a table or collection"
              title="Attach a table or collection (@)"
              disabled={!!disabledReason}
              onClick={() => {
                const pos = ref.current?.selectionStart ?? draft.length;
                const before = draft.slice(0, pos);
                const add = before && !/\s$/.test(before) ? " @" : "@";
                edit(before + add + draft.slice(pos), pos + add.length);
                focusAt(pos + add.length);
              }}
            >
              <AtSign className="size-3.5" />
            </Button>
            <div className="flex-1" />
            <ContextMeter usage={usage} />
            {working ? (
              <Button
                type="button"
                size="iconXs"
                variant="outline"
                className="rounded-pill"
                aria-label="Stop"
                title="Stop"
                onClick={actions.stop}
              >
                <Square className="size-3" />
              </Button>
            ) : (
              <Button
                type="submit"
                size="iconXs"
                className="rounded-pill"
                aria-label="Send"
                title="Send"
                disabled={!canSend}
              >
                <ArrowUp className="size-3.5" />
              </Button>
            )}
          </div>
        </div>
      </form>
    </div>
  );
}
