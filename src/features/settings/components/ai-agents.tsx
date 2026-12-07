import { useEffect, useState } from "react";
import { Bot, Loader2, Plus, RefreshCw, Trash2 } from "lucide-react";
import {
  aiAgentProvider,
  aiDetectAgents,
  splitArgs,
  type AiDetectedAgent,
  type AiProviderConfig,
} from "@/shared/api";
import { Button, Input, Label } from "@/shared/components/ui";
import { cn } from "@/shared/lib/utils";

const STATUS_TEXT: Record<AiDetectedAgent["status"], string> = {
  found: "Found",
  not_locked: "Not supported yet",
  not_found: "Not found",
  error: "Didn't answer",
};

/** The agents detection finds on this machine (AC-3), each with Add. Runs
 *  only `--version`. */
export function DetectedAgents({
  providers,
  onAdd,
}: {
  providers: AiProviderConfig[];
  onAdd: (p: AiProviderConfig) => void;
}) {
  const [agents, setAgents] = useState<AiDetectedAgent[] | null>(null);
  const [busy, setBusy] = useState(true);
  const [custom, setCustom] = useState({ command: "", args: "" });

  // Only answers set state, so the effect never sets it synchronously.
  function load() {
    return aiDetectAgents()
      .then(setAgents)
      .catch(() => setAgents([]))
      .finally(() => setBusy(false));
  }
  function detect() {
    setBusy(true);
    void load();
  }
  // Runs on open, and again when a path override changes what it finds.
  const overrides = providers
    .filter((p) => p.kind === "agent" && p.agent !== "custom")
    .map((p) => p.command ?? "")
    .join("\u0000");
  useEffect(() => {
    void load();
  }, [overrides]);

  return (
    <section className="flex flex-col gap-3">
      <div className="flex items-center justify-between">
        <div>
          <h3 className="text-body font-medium">Installed agents</h3>
          <p className="text-muted-foreground text-small">
            Agent tools on this machine. They run as you, with only DH
            Studio&apos;s database tools.
          </p>
        </div>
        <Button variant="outline" size="sm" disabled={busy} onClick={detect}>
          <RefreshCw className={cn("size-3.5", busy && "animate-spin")} />
          Refresh
        </Button>
      </div>
      <div className="bg-muted/40 rounded-dialog flex flex-col divide-y border">
        {agents === null ? (
          <div className="text-small text-muted-foreground flex items-center gap-2 p-3">
            <Loader2 className="size-3.5 animate-spin" />
            Looking for installed agents…
          </div>
        ) : (
          agents.map((a) => {
            const added = providers.some(
              (p) => p.kind === "agent" && p.agent === a.agent,
            );
            return (
              <div key={a.agent} className="flex items-center gap-3 px-3 py-2">
                <Bot className="text-muted-foreground size-4 shrink-0" />
                <div className="flex min-w-0 flex-1 flex-col">
                  <span className="text-small text-foreground font-medium">
                    {a.label}
                    {a.version && (
                      <span className="text-muted-foreground ml-2 font-normal">
                        {a.version}
                      </span>
                    )}
                  </span>
                  <span className="text-caption text-muted-foreground truncate">
                    {a.path ?? a.note ?? STATUS_TEXT[a.status]}
                    {a.path && a.note ? ` · ${a.note}` : ""}
                  </span>
                </div>
                <span
                  className={cn(
                    "text-caption shrink-0",
                    a.status === "found"
                      ? "text-success"
                      : "text-muted-foreground",
                  )}
                >
                  {STATUS_TEXT[a.status]}
                </span>
                <Button
                  variant="ghost"
                  size="sm"
                  disabled={added || a.status === "not_locked"}
                  onClick={() => onAdd(aiAgentProvider(a.agent, a.label))}
                >
                  {added ? "Added" : "Add"}
                </Button>
              </div>
            );
          })
        )}
      </div>
      <form
        className="bg-muted/40 rounded-dialog flex flex-col gap-2 border p-3"
        onSubmit={(e) => {
          e.preventDefault();
          const command = custom.command.trim();
          if (!command) return;
          onAdd(
            aiAgentProvider(
              "custom",
              command.split(/[\\/]/).pop() || "Custom agent",
              command,
              splitArgs(custom.args),
            ),
          );
          setCustom({ command: "", args: "" });
        }}
      >
        <span className="text-small font-medium">Another ACP agent</span>
        <div className="grid grid-cols-[1fr_1fr_auto] items-end gap-2">
          <div className="flex flex-col gap-1">
            <Label htmlFor="ai-custom-command" className="text-caption">
              Command
            </Label>
            <Input
              id="ai-custom-command"
              placeholder="my-agent"
              value={custom.command}
              onChange={(e) =>
                setCustom((c) => ({ ...c, command: e.target.value }))
              }
            />
          </div>
          <div className="flex flex-col gap-1">
            <Label htmlFor="ai-custom-args" className="text-caption">
              Arguments
            </Label>
            <Input
              id="ai-custom-args"
              placeholder="--acp"
              value={custom.args}
              onChange={(e) =>
                setCustom((c) => ({ ...c, args: e.target.value }))
              }
            />
          </div>
          <Button
            type="submit"
            size="sm"
            variant="outline"
            disabled={!custom.command.trim()}
          >
            <Plus className="size-3.5" />
            Add
          </Button>
        </div>
      </form>
    </section>
  );
}

/** A saved agent provider: Default, a path override for a known agent, or
 *  the command and arguments of a custom one. */
export function AgentCard({
  provider,
  is_default,
  onSave,
  onMakeDefault,
  onRemove,
}: {
  provider: AiProviderConfig;
  is_default: boolean;
  onSave: (next: AiProviderConfig) => Promise<void>;
  onMakeDefault: () => Promise<void>;
  onRemove: () => Promise<void>;
}) {
  const custom = provider.agent === "custom";
  const [command, setCommand] = useState(provider.command ?? "");
  const [args, setArgs] = useState((provider.args ?? []).join(" "));
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function run(f: () => Promise<void>) {
    setBusy(true);
    setError(null);
    try {
      await f();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  function commit() {
    const c = command.trim();
    if (custom && !c) {
      setCommand(provider.command ?? "");
      return;
    }
    const next: AiProviderConfig = { ...provider, command: c || undefined };
    if (custom) next.args = splitArgs(args);
    const same =
      next.command === provider.command &&
      (next.args ?? []).join(" ") === (provider.args ?? []).join(" ");
    if (!same) void run(() => onSave(next));
  }

  return (
    <div className="bg-muted/40 rounded-dialog flex flex-col gap-3 border p-4">
      <div className="flex items-center gap-2">
        <span className="text-body font-medium">{provider.label}</span>
        <span className="text-caption text-muted-foreground">
          Installed agent
        </span>
        {is_default ? (
          <span className="bg-primary/10 text-primary text-caption rounded-control px-1.5 py-0.5">
            Default
          </span>
        ) : (
          <Button
            variant="ghost"
            size="sm"
            disabled={busy}
            onClick={() => void run(onMakeDefault)}
          >
            Make default
          </Button>
        )}
        <span className="flex-1" />
        <Button
          variant="ghost"
          size="iconXs"
          aria-label={`Remove ${provider.label}`}
          title="Remove agent"
          disabled={busy}
          onClick={() => void run(onRemove)}
        >
          <Trash2 className="size-3.5" />
        </Button>
      </div>
      <div className={cn("grid gap-3", custom ? "grid-cols-2" : "grid-cols-1")}>
        <div className="flex flex-col gap-1.5">
          <Label htmlFor={`cmd-${provider.id}`} className="text-small">
            {custom ? "Command" : "Path"}
          </Label>
          <Input
            id={`cmd-${provider.id}`}
            placeholder={custom ? "my-agent" : "Found automatically"}
            value={command}
            onChange={(e) => setCommand(e.target.value)}
            onBlur={commit}
            onKeyDown={(e) => e.key === "Enter" && commit()}
          />
          {!custom && (
            <p className="text-caption text-muted-foreground">
              Leave empty to use the one detection finds.
            </p>
          )}
        </div>
        {custom && (
          <div className="flex flex-col gap-1.5">
            <Label htmlFor={`args-${provider.id}`} className="text-small">
              Arguments
            </Label>
            <Input
              id={`args-${provider.id}`}
              value={args}
              onChange={(e) => setArgs(e.target.value)}
              onBlur={commit}
              onKeyDown={(e) => e.key === "Enter" && commit()}
            />
          </div>
        )}
      </div>
      {error && (
        <p role="alert" className="text-small text-destructive">
          {error}
        </p>
      )}
    </div>
  );
}
