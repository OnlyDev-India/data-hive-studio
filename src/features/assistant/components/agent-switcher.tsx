import { useRef, useState } from "react";
import { Check, ChevronDown, Settings2 } from "lucide-react";
import {
  aiDetectAgents,
  aiProviderReady,
  type AiDetectedAgent,
  type AiProviderConfig,
  type AiSettingsView,
} from "@/shared/api/ai";
import { Button } from "@/shared/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/shared/components/ui/dropdown-menu";

export const SWITCH_BUSY_HINT = "Finish or stop the current reply first";

export interface SwitcherEntry {
  provider: AiProviderConfig;
  /** Why it can't start now, or null when it can (spec 0031 AC-11). */
  reason: string | null;
}

/** Every provider from Settings → AI, installed agents first, then API key
 *  providers, each in Settings order (AC-10), with the reason one can't
 *  start (AC-11). `detected` is null until detection answers: agents then
 *  show ready, and a start failure shows the start error (AC-14). */
export function switcherEntries(
  view: AiSettingsView,
  detected: AiDetectedAgent[] | null,
): SwitcherEntry[] {
  const agents = view.providers.filter((p) => p.kind === "agent");
  const apis = view.providers.filter((p) => p.kind !== "agent");
  return [...agents, ...apis].map((provider) => ({
    provider,
    reason: reasonFor(view, provider, detected),
  }));
}

function reasonFor(
  view: AiSettingsView,
  p: AiProviderConfig,
  detected: AiDetectedAgent[] | null,
): string | null {
  if (p.kind !== "agent") {
    if (aiProviderReady(view, p)) return null;
    return p.api === "openai_compat" ? "No server URL" : "No key";
  }
  // A custom agent is never detected, so it shows ready.
  const found = detected?.find((d) => d.agent === p.agent);
  if (!found) return null;
  if (found.status === "not_locked") return "Not available yet";
  if (found.status === "not_found" || found.status === "error")
    return "Not found";
  return null;
}

/** The provider dropdown in the chat header (spec 0031 AC-10 to AC-14).
 *  A pick saves the default and starts a new chat on it (`onPick`). */
export function AgentSwitcher({
  settings,
  busy,
  onPick,
  onManage,
}: {
  settings: AiSettingsView;
  busy: boolean;
  onPick: (providerId: string) => void;
  onManage: () => void;
}) {
  const [detected, setDetected] = useState<AiDetectedAgent[] | null>(null);
  // Detection runs once per panel session, on the first open.
  const asked = useRef(false);
  const current = settings.providers.find(
    (p) => p.id === settings.default_provider_id,
  );
  const entries = switcherEntries(settings, detected);

  function onOpenChange(open: boolean) {
    if (!open || asked.current) return;
    asked.current = true;
    aiDetectAgents()
      .then(setDetected)
      .catch(() => setDetected([]));
  }

  return (
    // The wrapper carries the tooltip: a disabled button shows none.
    <span className="min-w-0" title={busy ? SWITCH_BUSY_HINT : undefined}>
      <DropdownMenu onOpenChange={onOpenChange}>
        <DropdownMenuTrigger
          render={
            <Button
              variant="ghost"
              size="sm"
              disabled={busy}
              aria-label={`Provider: ${current?.label ?? "none"}`}
              className="text-muted-foreground text-caption h-6 max-w-[12rem] min-w-0 gap-1 px-1.5"
            >
              <span className="truncate">
                {current?.label ?? "Pick a provider"}
              </span>
              <ChevronDown className="size-3 shrink-0" />
            </Button>
          }
        />
        <DropdownMenuContent align="start" className="w-64">
          <DropdownMenuGroup>
            {entries.map(({ provider: p, reason }) => (
              <DropdownMenuItem
                key={p.id}
                disabled={reason !== null}
                onClick={() => p.id !== current?.id && onPick(p.id)}
                className="items-start"
              >
                <Check
                  aria-hidden
                  className={`mt-0.5 size-3.5 shrink-0 ${p.id === current?.id ? "" : "invisible"}`}
                />
                <span className="flex min-w-0 flex-col">
                  <span className="text-small truncate">{p.label}</span>
                  <span className="text-caption text-muted-foreground">
                    {reason ??
                      (p.kind === "agent"
                        ? "Installed agent"
                        : (p.model ?? "API key"))}
                  </span>
                </span>
              </DropdownMenuItem>
            ))}
          </DropdownMenuGroup>
          <DropdownMenuSeparator />
          <DropdownMenuItem onClick={onManage}>
            <Settings2 aria-hidden />
            Manage in Settings → AI
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
    </span>
  );
}
