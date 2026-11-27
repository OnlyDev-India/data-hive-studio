import {
  Check,
  ChevronDown,
  Eraser,
  MessageSquareText,
  Square,
  SquareTerminal,
} from "lucide-react";
import type { AiAgentAction, AiAgentView } from "@/shared/api";
import type { AgentTerm } from "@/shared/store/assistant";
import {
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/shared/components/ui";
import { cn } from "@/shared/lib/utils";

const AGENT_DEFAULT = "Agent default";

/** Mode names as the agents' logs record them. */
const MODE_LABELS: Record<string, string> = {
  default: "Ask before edits",
  acceptEdits: "Accept edits",
  plan: "Plan",
  auto: "Auto",
  bypassPermissions: "Bypass permissions",
};

export function modeLabel(mode: string | null): string {
  return mode ? (MODE_LABELS[mode] ?? mode) : AGENT_DEFAULT;
}

/** The controls over an installed agent's CLI (spec 0027 AC-8): each one
 *  types the agent's own command or key. The model and mode shown come
 *  from its log when it records them, else the last pick here. */
export function AgentHeader({
  term,
  live,
  view,
  onAction,
  onView,
}: {
  term: AgentTerm;
  /** The CLI is running. */
  live: boolean;
  view: AiAgentView;
  onAction: (action: AiAgentAction) => void;
  onView: (view: AiAgentView) => void;
}) {
  const p = term.profile;
  const model = term.model ?? AGENT_DEFAULT;
  return (
    <div className="flex h-8 shrink-0 items-center gap-1 border-b px-2">
      {p?.model_picker && (
        <DropdownMenu>
          <DropdownMenuTrigger
            render={
              <Button
                variant="ghost"
                size="sm"
                disabled={!live}
                className="text-caption text-muted-foreground h-6 max-w-[40%] min-w-0 gap-1 px-1.5"
                title="Model"
              >
                <span className="truncate">{model}</span>
                <ChevronDown className="size-3 shrink-0" />
              </Button>
            }
          />
          <DropdownMenuContent align="start" className="w-48">
            <DropdownMenuGroup>
              <DropdownMenuLabel className="text-caption">
                Model
              </DropdownMenuLabel>
              <DropdownMenuSeparator />
              {p.model_arg &&
                p.models.map((m) => (
                  <DropdownMenuItem
                    key={m}
                    onClick={() => onAction({ type: "set_model", name: m })}
                  >
                    <Check
                      className={cn(
                        "size-3.5 shrink-0",
                        term.model !== m && "invisible",
                      )}
                    />
                    <span className="text-small">{m}</span>
                  </DropdownMenuItem>
                ))}
              {p.model_arg && p.models.length > 0 && <DropdownMenuSeparator />}
              <DropdownMenuItem
                onClick={() => onAction({ type: "slash", command: "/model" })}
              >
                <SquareTerminal className="size-3.5 shrink-0" />
                <span className="text-small">
                  {p.model_arg ? "More…" : "Pick in the terminal…"}
                </span>
              </DropdownMenuItem>
            </DropdownMenuGroup>
          </DropdownMenuContent>
        </DropdownMenu>
      )}
      {p?.has_mode && (
        <Button
          variant="ghost"
          size="sm"
          disabled={!live}
          className="text-caption text-muted-foreground h-6 min-w-0 px-1.5"
          title={
            p.mode_opens_screen
              ? "Change mode (opens the agent's screen)"
              : "Next mode (Shift+Tab)"
          }
          onClick={() => onAction({ type: "cycle_mode" })}
        >
          <span className="truncate">{modeLabel(term.mode)}</span>
        </Button>
      )}
      <div className="flex-1" />
      {p?.chat && (
        <div
          role="radiogroup"
          aria-label="View"
          className="rounded-control flex shrink-0 border p-0.5"
        >
          {(
            [
              ["chat", MessageSquareText, "Chat"],
              ["terminal", SquareTerminal, "Terminal"],
            ] as const
          ).map(([v, Icon, label]) => (
            <button
              key={v}
              type="button"
              role="radio"
              aria-checked={view === v}
              aria-label={label}
              title={
                v === "chat" && !term.log_attached
                  ? "Chat shows once the agent's conversation starts"
                  : label
              }
              disabled={v === "chat" && !term.log_attached}
              onClick={() => onView(v)}
              className={cn(
                "rounded-inset text-muted-foreground px-1.5 py-0.5 disabled:opacity-50",
                view === v
                  ? "bg-accent text-foreground"
                  : "hover:text-foreground",
              )}
            >
              <Icon className="size-3.5" />
            </button>
          ))}
        </div>
      )}
      <Button
        variant="ghost"
        size="iconXs"
        aria-label="Clear the agent's conversation"
        title="Clear (/clear)"
        disabled={!live}
        onClick={() => onAction({ type: "clear" })}
      >
        <Eraser className="size-3.5" />
      </Button>
      <Button
        variant="ghost"
        size="iconXs"
        aria-label="Stop the agent"
        title="Stop"
        disabled={!live}
        onClick={() => onAction({ type: "interrupt" })}
      >
        <Square className="size-3.5" />
      </Button>
    </div>
  );
}
