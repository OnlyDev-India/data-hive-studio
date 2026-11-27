import { useState } from "react";
import { Info, X } from "lucide-react";
import { Button } from "@/shared/components/ui";

const SEEN_KEY = "assistant.agent-note-seen";

function readSeen(): boolean {
  try {
    return localStorage.getItem(SEEN_KEY) === "1";
  } catch {
    return false;
  }
}

/** The panel's first run note for installed agents (spec 0027 AC-4): what
 *  DH Studio guards and what it doesn't. Shown until you dismiss it. */
export function AgentNote({ label }: { label: string }) {
  const [seen, setSeen] = useState(readSeen);
  if (seen) return null;
  function dismiss() {
    setSeen(true);
    try {
      localStorage.setItem(SEEN_KEY, "1");
    } catch {
      // A private window: the note shows again next time.
    }
  }
  return (
    <div className="bg-muted/40 flex shrink-0 items-start gap-2 border-b px-3 py-2">
      <Info className="text-info mt-0.5 size-3.5 shrink-0" />
      <p className="text-caption text-muted-foreground min-w-0 flex-1">
        {label} runs here as the real program, under your account, with its own
        tools and its own permission prompts. DH Studio only guards its database
        tools: reads stay read only and every write waits for you. {label} keeps
        its own history on disk, which can hold schema and query results.
      </p>
      <Button
        variant="ghost"
        size="iconXs"
        aria-label="Dismiss"
        title="Dismiss"
        onClick={dismiss}
      >
        <X className="size-3.5" />
      </Button>
    </div>
  );
}
