import { Hand, SquareTerminal } from "lucide-react";
import type { AgentTerm } from "@/shared/store/assistant";
import { Button } from "@/shared/components/ui";

/** The CLI waits for an answer (spec 0027 AC-9): its request, Allow and
 *  Deny for a yes or no permission, and always a way to the terminal,
 *  where the full prompt is. */
export function WaitingCard({
  waiting,
  answers,
  onAllow,
  onDeny,
  onOpenTerminal,
}: {
  waiting: NonNullable<AgentTerm["waiting"]>;
  /** The agent's profile has answer keys. */
  answers: boolean;
  onAllow: () => void;
  onDeny: () => void;
  onOpenTerminal: () => void;
}) {
  const yes_no = waiting.kind === "permission" && answers;
  return (
    <div
      role="alert"
      className="border-warning/50 bg-warning/10 rounded-control flex flex-col gap-2 border p-2"
    >
      <div className="text-small text-foreground flex items-start gap-2">
        <Hand className="text-warning mt-0.5 size-3.5 shrink-0" />
        <span className="min-w-0 break-words">{waiting.text}</span>
      </div>
      <div className="flex flex-wrap items-center justify-end gap-2">
        <Button size="sm" variant="ghost" onClick={onOpenTerminal}>
          <SquareTerminal className="size-3" />
          Open in terminal
        </Button>
        {yes_no && (
          <>
            <Button size="sm" variant="outline" onClick={onDeny}>
              Deny
            </Button>
            <Button size="sm" onClick={onAllow}>
              Allow
            </Button>
          </>
        )}
      </div>
    </div>
  );
}
