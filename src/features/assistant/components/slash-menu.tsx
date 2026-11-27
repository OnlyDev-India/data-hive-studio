import { useEffect, useRef } from "react";
import { SquareTerminal } from "lucide-react";
import type { AiAgentCommand } from "@/shared/api";
import { cn } from "@/shared/lib/utils";

/** The commands matching what you typed after `/`: names that start with
 *  it first, then names that contain it. Closed (null) once the text isn't
 *  a lone command name. Pure, for tests. */
export function filterCommands(
  commands: AiAgentCommand[],
  draft: string,
): AiAgentCommand[] | null {
  if (!draft.startsWith("/") || /\s/.test(draft)) return null;
  const q = draft.toLowerCase();
  const starts = commands.filter((c) => c.name.toLowerCase().startsWith(q));
  const contains = commands.filter(
    (c) =>
      !c.name.toLowerCase().startsWith(q) &&
      c.name.toLowerCase().includes(q.slice(1)),
  );
  return [...starts, ...contains];
}

const SOURCE_LABEL: Record<AiAgentCommand["source"], string> = {
  builtin: "",
  user: "Yours",
  workspace: "Workspace",
};

/** The agent's built in commands plus yours (spec 0027 AC-7). The composer
 *  owns the keys; this draws the list and takes clicks. */
export function SlashMenu({
  items,
  active,
  onPick,
  onHover,
}: {
  items: AiAgentCommand[];
  active: number;
  onPick: (c: AiAgentCommand) => void;
  onHover: (i: number) => void;
}) {
  const listRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    listRef.current
      ?.querySelector(`[data-index="${active}"]`)
      ?.scrollIntoView({ block: "nearest" });
  }, [active]);
  if (items.length === 0)
    return (
      <div className="text-caption text-muted-foreground rounded-control border px-2 py-1.5">
        No command matches.
      </div>
    );
  return (
    <div
      ref={listRef}
      role="listbox"
      aria-label="Agent commands"
      className="bg-background rounded-control max-h-56 overflow-y-auto border py-1"
    >
      {items.map((c, i) => (
        <div
          key={c.name}
          role="option"
          aria-selected={i === active}
          data-index={i}
          onMouseDown={(e) => {
            // Keep the composer focused.
            e.preventDefault();
            onPick(c);
          }}
          onMouseEnter={() => onHover(i)}
          className={cn(
            "text-small flex cursor-pointer items-center gap-2 px-2 py-1",
            i === active && "bg-accent",
          )}
        >
          <span className="text-foreground shrink-0 font-mono">{c.name}</span>
          <span className="text-caption text-muted-foreground min-w-0 flex-1 truncate">
            {c.description}
          </span>
          {SOURCE_LABEL[c.source] && (
            <span className="text-caption text-muted-foreground shrink-0">
              {SOURCE_LABEL[c.source]}
            </span>
          )}
          {c.opens_screen && (
            <SquareTerminal
              className="text-muted-foreground size-3 shrink-0"
              aria-label="Opens in the terminal"
            />
          )}
        </div>
      ))}
    </div>
  );
}
