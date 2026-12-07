import {
  isValidElement,
  memo,
  useState,
  type ReactElement,
  type ReactNode,
} from "react";
import Markdown from "markdown-to-jsx";
import {
  AtSign,
  Ban,
  Brain,
  Check,
  ChevronRight,
  Copy,
  FileInput,
  RotateCcw,
} from "lucide-react";
import { Button } from "@/shared/components/ui/button";
import { useAssistantChat, type ChatItem } from "@/shared/store/assistant-chat";
import { insertable, insertIntoEditor } from "../lib/composer";
import { AppStepRow, ConnectCard } from "./chat-app-items";
import { ChatDbStep } from "./chat-db-step";

function codeText(node: ReactNode): string {
  if (typeof node === "string" || typeof node === "number") return String(node);
  if (Array.isArray(node)) return node.map(codeText).join("");
  if (isValidElement(node))
    return codeText((node as ReactElement<{ children?: ReactNode }>).props.children);
  return "";
}

/** The language markdown-to-jsx puts on a fenced block's `code`. */
function langOf(children: ReactNode): string {
  const child = Array.isArray(children) ? children[0] : children;
  if (!isValidElement(child)) return "";
  const cls = (child as ReactElement<{ className?: string }>).props.className;
  return /(?:^|\s)lang(?:uage)?-(\S+)/.exec(cls ?? "")?.[1] ?? "";
}

function useCopy(): [boolean, (text: string) => void] {
  const [copied, setCopied] = useState(false);
  return [
    copied,
    (text) =>
      void navigator.clipboard
        .writeText(text)
        .then(() => {
          setCopied(true);
          setTimeout(() => setCopied(false), 1500);
        })
        .catch(() => {}),
  ];
}

/** A fenced code block: its language, Copy, and for SQL or Mongo also
 *  Insert into editor as an inline diff (AC-19). */
function CodeBlock({ children }: { children?: ReactNode }) {
  const lang = langOf(children);
  const [copied, copy] = useCopy();
  const [note, setNote] = useState<string | null>(null);
  const text = codeText(children).replace(/\n$/, "");
  return (
    <div className="rounded-control overflow-hidden border">
      <div className="bg-muted/60 text-caption text-muted-foreground flex items-center gap-1 border-b px-2 py-0.5">
        <span className="font-mono">{lang || "text"}</span>
        <div className="flex-1" />
        {insertable(lang) && (
          <Button
            size="sm"
            variant="ghost"
            onClick={() =>
              void insertIntoEditor(text).then((err) => setNote(err))
            }
          >
            <FileInput className="size-3" />
            Insert into editor
          </Button>
        )}
        <Button
          size="sm"
          variant="ghost"
          aria-label={copied ? "Copied" : "Copy code"}
          onClick={() => copy(text)}
        >
          {copied ? <Check className="size-3" /> : <Copy className="size-3" />}
          {copied ? "Copied" : "Copy"}
        </Button>
      </div>
      <pre className="bg-muted text-small overflow-x-auto p-2 font-mono [&>code]:bg-transparent [&>code]:p-0">
        {children}
      </pre>
      {note && (
        <p role="alert" className="text-caption text-destructive px-2 py-1">
          {note}
        </p>
      )}
    </div>
  );
}

const markdownOptions = {
  overrides: {
    p: { props: { className: "text-body text-foreground" } },
    code: {
      props: {
        className: "bg-muted rounded-inset px-1 py-0.5 font-mono text-[0.85em]",
      },
    },
    pre: { component: CodeBlock },
    ul: { props: { className: "text-body list-disc space-y-1 pl-5" } },
    ol: { props: { className: "text-body list-decimal space-y-1 pl-5" } },
    table: {
      props: { className: "text-small w-full border-collapse" },
    },
    th: {
      props: { className: "border px-2 py-1 text-left font-medium" },
    },
    td: { props: { className: "border px-2 py-1 align-top" } },
  },
};

/** Earlier replies are memoized; only the streaming one renders again. */
export const ReplyText = memo(function ReplyText({ text }: { text: string }) {
  return (
    <div className="flex flex-col gap-2 overflow-x-auto break-words">
      <Markdown options={markdownOptions}>{text}</Markdown>
    </div>
  );
});

function time(at: number): string {
  return new Date(at).toLocaleTimeString([], {
    hour: "2-digit",
    minute: "2-digit",
  });
}

/** The time a message was sent, shown on hover or focus. */
function Time({ at }: { at: number }) {
  return (
    <time
      dateTime={new Date(at).toISOString()}
      className="text-caption text-muted-foreground opacity-0 transition-opacity group-focus-within:opacity-100 group-hover:opacity-100 motion-reduce:transition-none"
    >
      {time(at)}
    </time>
  );
}

function UserMessage({
  item,
}: {
  item: Extract<ChatItem, { kind: "user" }>;
}) {
  return (
    <div className="group flex flex-col items-end gap-0.5">
      <div className="bg-muted text-body text-foreground rounded-surface flex max-w-[85%] flex-col gap-1 px-3 py-2 break-words">
        {item.label && (
          <details className="text-small">
            <summary className="text-muted-foreground cursor-pointer font-medium">
              {item.label}
            </summary>
            {item.detail && (
              <pre className="bg-background rounded-control text-caption mt-1 max-h-40 overflow-auto p-2 font-mono whitespace-pre-wrap">
                {item.detail}
              </pre>
            )}
          </details>
        )}
        {item.chips && (
          <span className="text-caption text-muted-foreground flex flex-wrap gap-1">
            {item.chips.map((c) => (
              <span key={c} className="inline-flex items-center gap-0.5">
                <AtSign className="size-3" />
                {c}
              </span>
            ))}
          </span>
        )}
        {item.text && <span className="whitespace-pre-wrap">{item.text}</span>}
      </div>
      <Time at={item.at} />
    </div>
  );
}

function Reply({
  item,
  onRetry,
}: {
  item: Extract<ChatItem, { kind: "reply" }>;
  onRetry: (() => void) | null;
}) {
  const [copied, copy] = useCopy();
  if (!item.text) return null;
  return (
    <div className="group flex flex-col gap-1">
      <ReplyText text={item.text} />
      {item.done && (
        <div className="flex items-center gap-1 opacity-0 transition-opacity group-focus-within:opacity-100 group-hover:opacity-100 motion-reduce:transition-none">
          <Button
            size="iconXs"
            variant="ghost"
            aria-label={copied ? "Copied" : "Copy reply"}
            title={copied ? "Copied" : "Copy"}
            onClick={() => copy(item.text)}
          >
            {copied ? <Check className="size-3" /> : <Copy className="size-3" />}
          </Button>
          {onRetry && (
            <Button
              size="iconXs"
              variant="ghost"
              aria-label="Retry"
              title="Retry"
              onClick={onRetry}
            >
              <RotateCcw className="size-3" />
            </Button>
          )}
          <Time at={item.at} />
        </div>
      )}
    </div>
  );
}

/** "Thought for N s", collapsed; open shows what the agent thought. */
function Thinking({
  item,
}: {
  item: Extract<ChatItem, { kind: "thinking" }>;
}) {
  const secs = Math.max(1, Math.round((item.durationMs ?? 0) / 1000));
  const label = item.done ? `Thought for ${secs} s` : "Thinking…";
  if (!item.text) {
    return (
      <p className="text-small text-muted-foreground flex items-center gap-2">
        <Brain className="size-3.5 shrink-0" />
        {label}
      </p>
    );
  }
  return (
    <details className="group/think text-small text-muted-foreground">
      <summary className="flex cursor-pointer list-none items-center gap-2">
        <ChevronRight className="size-3.5 shrink-0 transition-transform group-open/think:rotate-90 motion-reduce:transition-none" />
        {label}
      </summary>
      <p className="border-l-border mt-1 ml-1.5 border-l pl-3 whitespace-pre-wrap">
        {item.text}
      </p>
    </details>
  );
}

export function Item({
  item,
  onRetry,
}: {
  item: ChatItem;
  /** Retry for a finished reply: sends your message before it again. */
  onRetry: (() => void) | null;
}) {
  switch (item.kind) {
    case "user":
      return <UserMessage item={item} />;
    case "reply":
      return <Reply item={item} onRetry={onRetry} />;
    case "thinking":
      return <Thinking item={item} />;
    case "app_step":
      return <AppStepRow item={item} />;
    case "connect_card":
      return <ConnectCard item={item} />;
    case "db_step":
      return <ChatDbStep item={item} />;
    case "blocked":
      return (
        <div className="text-small text-muted-foreground flex items-center gap-2">
          <Ban className="size-3.5 shrink-0" />
          Blocked: {item.tool}
        </div>
      );
    case "notice":
      return (
        <p className="text-caption text-muted-foreground text-center">
          {item.text}
        </p>
      );
  }
}

/** The text a screen reader hears when a reply finishes (AC-38). */
export function useAnnouncement(): string {
  return useAssistantChat((s) => {
    if (s.status === "working") return "";
    for (let i = s.items.length - 1; i >= 0; i--) {
      const it = s.items[i];
      if (it.kind === "user") return "";
      if (it.kind === "reply" && it.done && it.text)
        return `Assistant replied: ${it.text.slice(0, 200)}`;
    }
    return "";
  });
}
