import { useCallback, useEffect, useState } from "react";
import { Check, ChevronDown } from "lucide-react";
import {
  AI_ACCESS_HINTS,
  AI_ACCESS_LABELS,
  aiAccessGet,
  aiAccessSet,
  aiErrorCode,
  type AiAccess,
  type AiAccessView,
} from "@/shared/api";
import { AiProductionConfirm } from "@/shared/components/ai-production-confirm";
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

const LEVELS: AiAccess[] = ["off", "schema", "schema_results"];

/** A connection's AI access level, read from Rust (a local file, no
 *  network). Until spec 0029 step 9 removes this per tab picker, it sets
 *  the same level as the Settings → AI list (spec 0031). */
export function useConnectionAccess(connId: string) {
  const [access, setAccess] = useState<AiAccessView | null>(null);
  const reload = useCallback(() => {
    void aiAccessGet({ connId })
      .then(setAccess)
      .catch(() => setAccess(null));
  }, [connId]);
  useEffect(reload, [reload]);
  return { access, reload };
}

/** The note naming every other saved entry for the same connection
 *  (spec 0030 AC-9), or null when there is none. */
export function alsoSavedNote(access: AiAccessView): string | null {
  if (access.also.length === 0) return null;
  const names = access.also.map(
    (a) => `${a.name} (${AI_ACCESS_LABELS[a.level]})`,
  );
  const list =
    names.length === 1
      ? names[0]
      : `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;
  return `Also saved as ${list}, the stricter level applies.`;
}

export function AccessPicker({
  access,
  onChanged,
}: {
  access: AiAccessView;
  onChanged: () => void;
}) {
  const [confirming, setConfirming] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // The entry Rust reports for this connection (spec 0030 AC-8).
  const savedName = access.saved_name;
  const note = alsoSavedNote(access);

  async function apply(level: AiAccess, ack: boolean) {
    if (!savedName) return;
    setError(null);
    try {
      await aiAccessSet(savedName, level, ack);
      setConfirming(false);
      onChanged();
    } catch (e) {
      if (aiErrorCode(e) === "needs_production_ack") setConfirming(true);
      else setError(e instanceof Error ? e.message : String(e));
    }
  }

  return (
    <>
      <DropdownMenu>
        <DropdownMenuTrigger
          render={
            <Button
              variant="ghost"
              size="sm"
              className="text-muted-foreground text-caption h-6 gap-1 px-1.5"
              title={
                access.saved
                  ? "What this connection may send to the assistant"
                  : "Save this connection to change what it may send"
              }
            >
              {AI_ACCESS_LABELS[access.level]}
              <ChevronDown className="size-3" />
            </Button>
          }
        />
        <DropdownMenuContent align="end" className="w-64">
          <DropdownMenuGroup>
            <DropdownMenuLabel className="text-caption">
              Sent from this connection
              {!access.explicit && " (follows its label)"}
            </DropdownMenuLabel>
            <DropdownMenuSeparator />
            {LEVELS.map((level) => (
              <DropdownMenuItem
                key={level}
                disabled={!access.saved}
                onClick={() => void apply(level, false)}
                className="items-start"
              >
                <Check
                  className={`mt-0.5 size-3.5 shrink-0 ${level === access.level ? "" : "invisible"}`}
                />
                <span className="flex flex-col">
                  <span className="text-small">{AI_ACCESS_LABELS[level]}</span>
                  <span className="text-caption text-muted-foreground">
                    {AI_ACCESS_HINTS[level]}
                  </span>
                </span>
              </DropdownMenuItem>
            ))}
          </DropdownMenuGroup>
          {note && (
            <p className="text-caption text-muted-foreground px-2 py-1.5">
              {note}
            </p>
          )}
          {!access.saved && (
            <p className="text-caption text-muted-foreground px-2 py-1.5">
              This connection isn't saved, so it follows its label. Save it to
              change the level.
            </p>
          )}
          {error && (
            <p
              role="alert"
              className="text-caption text-destructive px-2 py-1.5"
            >
              {error}
            </p>
          )}
        </DropdownMenuContent>
      </DropdownMenu>

      <AiProductionConfirm
        open={confirming}
        provider={access.provider_label}
        onCancel={() => setConfirming(false)}
        onAllow={() => void apply("schema_results", true)}
      />
    </>
  );
}
