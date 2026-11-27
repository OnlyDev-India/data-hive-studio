import { useEffect, useRef, useState } from "react";
import { CornerDownLeft, Sparkles, X } from "lucide-react";
import { Button } from "@/shared/components/ui/button";
import { Input } from "@/shared/components/ui/input";

/** The Cmd+K bar (spec 0029 AC-32): a one line request over the editor. It
 *  goes to the app wide assistant with this tab's text and selection, and
 *  the answer comes back as an inline diff. `onAsk` returns why the
 *  request could not go, or null. */
export function EditorAskBar({
  open,
  onOpenChange,
  onAsk,
  onDone,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onAsk: (request: string) => string | null;
  /** Gives focus back to the editor. */
  onDone: () => void;
}) {
  const input = useRef<HTMLInputElement>(null);
  const [text, setText] = useState("");
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (open) input.current?.focus();
  }, [open]);

  if (!open) return null;

  function close() {
    setError(null);
    onOpenChange(false);
    onDone();
  }

  function submit() {
    const why = onAsk(text.trim());
    if (why) {
      setError(why);
      return;
    }
    setText("");
    close();
  }

  return (
    <div
      role="dialog"
      aria-label="Ask the assistant"
      className="bg-popover rounded-control absolute top-2 right-2 left-2 z-30 mx-auto flex max-w-xl flex-col gap-1 border p-1 shadow-md"
    >
      <div className="flex items-center gap-1">
        <Sparkles className="text-muted-foreground ml-1 size-3.5 shrink-0" />
        <Input
          ref={input}
          value={text}
          aria-label="What should the assistant write or change?"
          placeholder="Write or change the query… (uses the selection if any)"
          className="h-7 flex-1 border-0 shadow-none focus-visible:ring-0"
          onChange={(e) => {
            setText(e.target.value);
            setError(null);
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.nativeEvent.isComposing) {
              e.preventDefault();
              submit();
            } else if (e.key === "Escape") {
              e.preventDefault();
              close();
            }
          }}
        />
        <Button
          variant="ghost"
          size="iconXs"
          aria-label="Send to the assistant"
          title="Send"
          disabled={!text.trim()}
          onClick={submit}
        >
          <CornerDownLeft className="size-3.5" />
        </Button>
        <Button
          variant="ghost"
          size="iconXs"
          aria-label="Close"
          title="Close"
          onClick={close}
        >
          <X className="size-3.5" />
        </Button>
      </div>
      {error && (
        <p role="alert" className="text-caption text-destructive px-2 pb-1">
          {error}
        </p>
      )}
    </div>
  );
}
