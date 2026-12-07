import { useState } from "react";
import { History, Loader2, Trash2 } from "lucide-react";
import { Button } from "@/shared/components/ui/button";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/shared/components/ui/popover";
import {
  aiHistoryClear,
  aiSessionDelete,
  aiSessionsList,
  type AiHistoryEntry,
} from "@/shared/api/ai";

function when(at: number): string {
  const d = new Date(at);
  const today = new Date().toDateString() === d.toDateString();
  return today
    ? d.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" })
    : d.toLocaleDateString([], { month: "short", day: "numeric" });
}

/** History in the panel header (spec 0029 AC-29 to AC-31): past chats for
 *  the current provider, newest first. Picking one resumes it. */
export function HistoryButton({
  providerId,
  onPick,
}: {
  providerId: string;
  onPick: (id: string) => void;
}) {
  const [open, setOpen] = useState(false);
  const [items, setItems] = useState<AiHistoryEntry[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [confirming, setConfirming] = useState(false);

  async function load() {
    setItems(null);
    setError(null);
    try {
      setItems(await aiSessionsList(providerId));
    } catch (e) {
      setError(String(e));
    }
  }

  function onOpenChange(next: boolean) {
    setOpen(next);
    setConfirming(false);
    if (next) void load();
  }

  async function remove(id: string) {
    try {
      await aiSessionDelete(providerId, id);
      setItems((list) => list?.filter((i) => i.id !== id) ?? null);
    } catch (e) {
      setError(String(e));
    }
  }

  async function clearAll() {
    try {
      await aiHistoryClear();
      setConfirming(false);
      await load();
    } catch (e) {
      setError(String(e));
    }
  }

  return (
    <Popover open={open} onOpenChange={onOpenChange}>
      <PopoverTrigger
        render={
          <Button
            variant="ghost"
            size="iconXs"
            aria-label="History"
            title="History"
          >
            <History className="size-3.5" />
          </Button>
        }
      />
      <PopoverContent align="end" className="flex w-80 flex-col gap-1 p-1">
        <p className="text-caption text-muted-foreground px-2 pt-1">
          Past chats
        </p>
        {error && (
          <p role="alert" className="text-small text-destructive px-2">
            {error}
          </p>
        )}
        {!items && !error ? (
          <div className="text-muted-foreground flex justify-center p-3">
            <Loader2 className="size-4 motion-safe:animate-spin" />
          </div>
        ) : items?.length === 0 ? (
          <p className="text-small text-muted-foreground px-2 py-3">
            No past chats yet.
          </p>
        ) : (
          <ul className="flex max-h-80 flex-col overflow-y-auto">
            {items?.map((it) => (
              <li key={it.id} className="group flex items-center gap-1">
                <button
                  type="button"
                  className="hover:bg-muted focus-visible:bg-muted rounded-control flex min-w-0 flex-1 items-baseline gap-2 px-2 py-1.5 text-left outline-none"
                  onClick={() => {
                    setOpen(false);
                    onPick(it.id);
                  }}
                >
                  <span className="text-small text-foreground flex-1 truncate">
                    {it.title}
                  </span>
                  <span className="text-caption text-muted-foreground shrink-0">
                    {when(it.updated_at)}
                  </span>
                </button>
                <Button
                  variant="ghost"
                  size="iconXs"
                  aria-label={`Delete ${it.title}`}
                  title="Delete"
                  className="opacity-0 group-focus-within:opacity-100 group-hover:opacity-100"
                  onClick={() => void remove(it.id)}
                >
                  <Trash2 className="size-3.5" />
                </Button>
              </li>
            ))}
          </ul>
        )}
        <div className="border-t px-1 pt-1">
          {confirming ? (
            <div className="flex flex-col gap-2 p-1">
              <p className="text-small text-foreground">
                Delete every assistant chat? Your other projects' sessions are
                not touched.
              </p>
              <div className="flex gap-2">
                <Button
                  size="sm"
                  variant="destructive"
                  onClick={() => void clearAll()}
                >
                  Clear history
                </Button>
                <Button
                  size="sm"
                  variant="ghost"
                  onClick={() => setConfirming(false)}
                >
                  Cancel
                </Button>
              </div>
            </div>
          ) : (
            <Button
              size="sm"
              variant="ghost"
              className="w-full justify-start"
              disabled={items?.length === 0}
              onClick={() => setConfirming(true)}
            >
              <Trash2 className="size-3.5" />
              Clear history
            </Button>
          )}
        </div>
      </PopoverContent>
    </Popover>
  );
}
