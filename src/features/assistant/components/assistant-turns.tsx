import { useRef, useState, type ReactNode } from "react";
import Markdown from "markdown-to-jsx";
import { AlertCircle, Check, Copy, FileDiff, Loader2 } from "lucide-react";
import type { AssistantTurn } from "@/shared/store/assistant";
import { cn } from "@/shared/lib/utils";
import { StepRow, type StepActions } from "./assistant-steps";

/** A fenced code block with Copy. */
function CodeBlock({ children }: { children?: ReactNode }) {
  const ref = useRef<HTMLPreElement>(null);
  const [copied, setCopied] = useState(false);
  function copy() {
    const text = ref.current?.textContent ?? "";
    void navigator.clipboard
      .writeText(text)
      .then(() => {
        setCopied(true);
        setTimeout(() => setCopied(false), 1500);
      })
      .catch(() => {});
  }
  return (
    <div className="group relative">
      <pre
        ref={ref}
        className="bg-muted rounded-control text-small overflow-x-auto p-2 font-mono [&>code]:bg-transparent [&>code]:p-0"
      >
        {children}
      </pre>
      <button
        type="button"
        onClick={copy}
        aria-label={copied ? "Copied" : "Copy code"}
        title={copied ? "Copied" : "Copy code"}
        className="bg-background text-muted-foreground hover:text-foreground rounded-inset absolute top-1 right-1 border p-1 opacity-0 transition-opacity group-hover:opacity-100 focus-visible:opacity-100"
      >
        {copied ? <Check className="size-3" /> : <Copy className="size-3" />}
      </button>
    </div>
  );
}

export const markdownOptions = {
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
  },
};

export function TurnView({
  turn,
  working,
  actions,
}: {
  turn: AssistantTurn;
  /** The task is still running and this is its turn. */
  working: boolean;
  actions: StepActions;
}) {
  if (turn.role === "user") {
    return (
      <div className="flex justify-end">
        <div className="bg-muted text-body text-foreground rounded-surface max-w-[85%] px-3 py-2 whitespace-pre-wrap">
          {turn.text}
        </div>
      </div>
    );
  }
  if (turn.role === "note") {
    return (
      <p className="text-caption text-muted-foreground text-center">
        {turn.text}
      </p>
    );
  }
  const thinking =
    working && !turn.text && turn.steps.every((s) => s.status !== "running");
  return (
    <div className="flex flex-col gap-2">
      {turn.steps.length > 0 && (
        <div className="flex flex-col gap-1">
          {turn.steps.map((s) => (
            <StepRow key={s.call_id} step={s} actions={actions} />
          ))}
        </div>
      )}
      {turn.text && (
        <div className="flex flex-col gap-2 break-words">
          <Markdown options={markdownOptions}>{turn.text}</Markdown>
        </div>
      )}
      {thinking && (
        <div className="text-small text-muted-foreground flex items-center gap-2">
          <Loader2 className="size-3.5 animate-spin" />
          Thinking…
        </div>
      )}
      {turn.suggestion && (
        <div className="bg-diff-add text-diff-add-foreground text-small rounded-control flex items-start gap-2 px-2 py-1.5">
          <FileDiff className="mt-0.5 size-3.5 shrink-0" />
          <span>
            Suggested in the editor: {turn.suggestion}. Accept or reject each
            change there.
          </span>
        </div>
      )}
      {turn.error && (
        <div
          role="alert"
          className={cn(
            "text-small flex items-start gap-2",
            turn.error.kind === "stopped"
              ? "text-muted-foreground"
              : "text-destructive",
          )}
        >
          <AlertCircle className="mt-0.5 size-3.5 shrink-0" />
          <div className="flex min-w-0 flex-col gap-1">
            <span>{turn.error.message}</span>
            {turn.error.stderr_tail && (
              <details>
                <summary className="text-muted-foreground cursor-pointer">
                  The agent&apos;s last output
                </summary>
                <pre className="bg-muted text-muted-foreground rounded-control text-caption mt-1 max-h-48 overflow-auto p-2 font-mono whitespace-pre-wrap">
                  {turn.error.stderr_tail}
                </pre>
              </details>
            )}
          </div>
        </div>
      )}
    </div>
  );
}
