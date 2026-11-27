import { Check, ChevronDown } from "lucide-react";
import type { AiProviderConfig } from "@/shared/api";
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

/** Which provider answers in this tab (AC-5). Picking another starts a
 *  fresh conversation. */
export function ProviderPicker({
  providers,
  active,
  disabled,
  onPick,
}: {
  providers: AiProviderConfig[];
  active: AiProviderConfig;
  disabled: boolean;
  onPick: (p: AiProviderConfig) => void;
}) {
  return (
    <DropdownMenu>
      <DropdownMenuTrigger
        render={
          <Button
            variant="ghost"
            size="sm"
            disabled={disabled}
            className="text-muted-foreground text-caption h-6 min-w-0 gap-1 px-1.5"
            title="Which AI answers in this tab"
          >
            <span className="truncate">
              {active.kind === "agent"
                ? active.label
                : (active.model ?? active.label)}
            </span>
            <ChevronDown className="size-3 shrink-0" />
          </Button>
        }
      />
      <DropdownMenuContent align="start" className="w-60">
        <DropdownMenuGroup>
          <DropdownMenuLabel className="text-caption">
            Answer with (starts a fresh conversation)
          </DropdownMenuLabel>
          <DropdownMenuSeparator />
          {providers.map((p) => (
            <DropdownMenuItem
              key={p.id}
              onClick={() => p.id !== active.id && onPick(p)}
              className="items-start"
            >
              <Check
                className={`mt-0.5 size-3.5 shrink-0 ${p.id === active.id ? "" : "invisible"}`}
              />
              <span className="flex flex-col">
                <span className="text-small">{p.label}</span>
                <span className="text-caption text-muted-foreground">
                  {p.kind === "agent"
                    ? "Installed agent"
                    : (p.model ?? "API key")}
                </span>
              </span>
            </DropdownMenuItem>
          ))}
        </DropdownMenuGroup>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
