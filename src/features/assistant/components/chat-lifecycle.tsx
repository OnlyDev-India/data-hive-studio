import { useState } from "react";
import {
  Check,
  Copy,
  KeyRound,
  MessageSquarePlus,
  RotateCcw,
} from "lucide-react";
import { Button } from "@/shared/components/ui/button";
import { useAssistantChat } from "@/shared/store/assistant-chat";

/** The sign in card (spec 0029 AC-28): the agent signs in in your own
 *  terminal, so no password or token passes through DH Studio. Retry starts
 *  it again on the same conversation. */
export function SignInCard({ onRetry }: { onRetry: () => void }) {
  const card = useAssistantChat((s) => s.signIn);
  const [copied, setCopied] = useState(false);
  if (!card) return null;
  // "claude, then /login": copy the program, show the rest as the next step.
  const [program, ...then] = card.command.split(", then ");

  function copy() {
    void navigator.clipboard.writeText(program).then(() => {
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    });
  }

  return (
    <div
      role="alert"
      className="text-small rounded-control m-2 flex flex-col gap-2 border p-3"
    >
      <div className="text-foreground flex items-center gap-2 font-medium">
        <KeyRound className="size-3.5" />
        Sign in to {card.agent}
      </div>
      {card.reason && <p className="text-muted-foreground">{card.reason}</p>}
      <p className="text-muted-foreground">
        Run this in your own terminal
        {then.length ? `, then type ${then.join(", then ")}` : ""}:
      </p>
      <div className="bg-muted rounded-control flex items-center gap-2 py-1 pr-1 pl-2">
        <code className="text-caption text-foreground flex-1 font-mono">
          {program}
        </code>
        <Button
          variant="ghost"
          size="iconXs"
          aria-label={copied ? "Copied" : "Copy the command"}
          title="Copy"
          onClick={copy}
        >
          {copied ? (
            <Check className="size-3.5" />
          ) : (
            <Copy className="size-3.5" />
          )}
        </Button>
      </div>
      <Button
        size="sm"
        variant="outline"
        className="self-start"
        onClick={onRetry}
      >
        <RotateCcw className="size-3.5" />
        Retry
      </Button>
    </div>
  );
}

/** The agent exited, or the tripwire stopped it (AC-35): its code and last
 *  lines, Resume when its session can go on, and New chat. */
export function ExitBanner({
  onResume,
  onNewChat,
}: {
  onResume: () => void;
  onNewChat: () => void;
}) {
  const status = useAssistantChat((s) => s.status);
  const exited = useAssistantChat((s) => s.exited);
  const canResume = useAssistantChat(
    (s) => s.status === "exited" && !!s.exited?.canResume && !!s.agentSessionId,
  );
  if (status !== "exited" && status !== "stopped") return null;
  return (
    <div
      role="alert"
      className="text-small rounded-control m-2 flex flex-col gap-2 border p-2"
    >
      <span className="text-foreground">
        {status === "stopped"
          ? "This chat was stopped."
          : `The agent exited${exited?.code != null ? ` with code ${exited.code}` : ""}.`}
      </span>
      {exited?.tail && (
        <details>
          <summary className="text-muted-foreground cursor-pointer">
            Its last output
          </summary>
          <pre className="bg-muted text-muted-foreground rounded-control text-caption mt-1 max-h-48 overflow-auto p-2 font-mono whitespace-pre-wrap">
            {exited.tail}
          </pre>
        </details>
      )}
      <div className="flex gap-2">
        {canResume && (
          <Button size="sm" variant="outline" onClick={onResume}>
            <RotateCcw className="size-3.5" />
            Resume
          </Button>
        )}
        <Button size="sm" variant="outline" onClick={onNewChat}>
          <MessageSquarePlus className="size-3.5" />
          New chat
        </Button>
      </div>
    </div>
  );
}
