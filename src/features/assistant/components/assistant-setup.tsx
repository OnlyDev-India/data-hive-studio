import { useEffect, useState } from "react";
import {
  Bot,
  KeyRound,
  Loader2,
  RefreshCw,
  ShieldCheck,
  Sparkles,
  Terminal,
} from "lucide-react";
import {
  AI_API_KINDS,
  aiAgentProvider,
  aiApiProvider,
  aiDetectAgents,
  aiKeySet,
  aiSettingsGet,
  aiSettingsOf,
  aiSettingsSave,
  splitArgs,
  type AiApiKind,
  type AiDetectedAgent,
  type AiProviderConfig,
  type AiSettingsView,
} from "@/shared/api";
import { Button, Input, Label } from "@/shared/components/ui";
import { cn } from "@/shared/lib/utils";

/** What you picked to answer: a detected agent, an API key, or your own
 *  ACP agent command. */
type Choice =
  | { kind: "agent"; agent: AiDetectedAgent }
  | { kind: "key" }
  | { kind: "custom" };

function choiceKey(c: Choice): string {
  return c.kind === "agent" ? `agent:${c.agent.agent}` : c.kind;
}

/** First run setup (AC-2): what leaves the machine, the detected agents and
 *  the API key choice (AC-3), and Turn on, which saves `enabled`,
 *  `setup_done` and the default provider. Shown by every entry point until
 *  the assistant is on (AC-1). Detection runs only `--version`. */
export function AssistantSetup({
  settings,
  onDone,
}: {
  settings: AiSettingsView | null;
  onDone: (next: AiSettingsView) => void;
}) {
  const first_key = settings?.providers.find((p) => p.kind === "api");
  const [api, setApi] = useState<AiApiKind>(first_key?.api ?? "anthropic");
  const existing_key = settings?.providers.find(
    (p) => p.kind === "api" && p.api === api,
  );
  const has_key = existing_key ? !!settings?.has_key[existing_key.id] : false;
  const kind = AI_API_KINDS[api];
  const [agents, setAgents] = useState<AiDetectedAgent[] | null>(null);
  const [detecting, setDetecting] = useState(true);
  const [choice, setChoice] = useState<Choice | null>(null);
  const [key, setKey] = useState("");
  const [model, setModel] = useState(first_key?.model ?? kind.model);
  const [base_url, setBaseUrl] = useState(first_key?.base_url ?? "");
  const [command, setCommand] = useState("");
  const [args, setArgs] = useState("");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  // Only answers set state, so the effect never sets it synchronously.
  function load() {
    return aiDetectAgents()
      .then((found) => {
        setAgents(found);
        // Preselect the first agent that is ready, else the key path.
        setChoice((c) => {
          if (c) return c;
          const first = found.find((a) => a.status === "found");
          return first ? { kind: "agent", agent: first } : { kind: "key" };
        });
      })
      .catch(() => setChoice((c) => c ?? { kind: "key" }))
      .finally(() => setDetecting(false));
  }
  function detect() {
    setDetecting(true);
    void load();
  }
  useEffect(() => {
    void load();
  }, []);

  const can_save =
    choice?.kind === "agent"
      ? choice.agent.status === "found"
      : choice?.kind === "custom"
        ? command.trim().length > 0
        : choice?.kind === "key"
          ? (kind.key_optional || has_key || key.trim().length > 0) &&
            model.trim().length > 0 &&
            (api !== "openai_compat" ||
              /^https?:\/\/\S+$/.test(base_url.trim()))
          : false;

  function pick_api(next: AiApiKind) {
    setApi(next);
    const saved = settings?.providers.find(
      (p) => p.kind === "api" && p.api === next,
    );
    setModel(saved?.model ?? AI_API_KINDS[next].model);
    setBaseUrl(saved?.base_url ?? "");
  }

  const sent_to =
    choice?.kind === "agent"
      ? choice.agent.label
      : choice?.kind === "custom"
        ? "your agent"
        : api === "openai_compat"
          ? "your server"
          : kind.label;

  async function turn_on() {
    if (!choice) return;
    setSaving(true);
    setError(null);
    try {
      const current = aiSettingsOf(await aiSettingsGet());
      let provider: AiProviderConfig;
      if (choice.kind === "agent") {
        provider =
          current.providers.find(
            (p) => p.kind === "agent" && p.agent === choice.agent.agent,
          ) ?? aiAgentProvider(choice.agent.agent, choice.agent.label);
      } else if (choice.kind === "custom") {
        provider = aiAgentProvider(
          "custom",
          command.trim().split(/[\\/]/).pop() || "Custom agent",
          command.trim(),
          splitArgs(args),
        );
      } else {
        provider = {
          ...(existing_key ?? aiApiProvider(api)),
          model: model.trim(),
          ...(api === "openai_compat" ? { base_url: base_url.trim() } : {}),
        };
      }
      await aiSettingsSave({
        ...current,
        providers: [
          ...current.providers.filter((p) => p.id !== provider.id),
          provider,
        ],
        enabled: true,
        setup_done: true,
        default_provider_id: provider.id,
      });
      if (choice.kind === "key" && key.trim())
        await aiKeySet(provider.id, key.trim());
      onDone(await aiSettingsGet());
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setSaving(false);
    }
  }

  const option = (
    c: Choice,
    title: string,
    detail: string,
    icon: React.ReactNode,
    disabled = false,
  ) => {
    const selected = choice !== null && choiceKey(choice) === choiceKey(c);
    return (
      <button
        key={choiceKey(c)}
        type="button"
        role="radio"
        aria-checked={selected}
        disabled={disabled}
        onClick={() => setChoice(c)}
        className={cn(
          "rounded-control flex items-start gap-2.5 border px-3 py-2 text-left",
          selected ? "border-primary bg-primary/5" : "hover:bg-accent",
          disabled && "cursor-not-allowed opacity-60 hover:bg-transparent",
        )}
      >
        <span className="text-muted-foreground mt-0.5 shrink-0">{icon}</span>
        <span className="flex min-w-0 flex-col">
          <span className="text-small text-foreground font-medium">
            {title}
          </span>
          <span className="text-caption text-muted-foreground truncate">
            {detail}
          </span>
        </span>
      </button>
    );
  };

  const usable = (agents ?? []).filter((a) => a.status !== "not_found");

  return (
    <div className="flex flex-col gap-5 p-4">
      <div className="flex flex-col gap-2">
        <div className="bg-primary/10 text-primary rounded-control flex size-9 items-center justify-center">
          <Sparkles className="size-4.5" />
        </div>
        <h2 className="text-heading text-foreground font-semibold">
          Query assistant
        </h2>
        <p className="text-body text-muted-foreground">
          Ask in plain English and get a query for this connection, shown as a
          change you can accept line by line. It works through an AI you already
          have.
        </p>
      </div>

      <form
        className="flex flex-col gap-3"
        onSubmit={(e) => {
          e.preventDefault();
          if (can_save && !saving) void turn_on();
        }}
      >
        <div className="flex items-center justify-between">
          <span className="text-small text-foreground font-medium">
            Answer with
          </span>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            disabled={detecting}
            onClick={detect}
            title="Look for installed agents again"
          >
            <RefreshCw
              className={cn("size-3.5", detecting && "animate-spin")}
            />
            Refresh
          </Button>
        </div>
        <div
          role="radiogroup"
          aria-label="Answer with"
          className="flex flex-col gap-1.5"
        >
          {detecting && agents === null ? (
            <div className="text-small text-muted-foreground flex items-center gap-2 px-1 py-1">
              <Loader2 className="size-3.5 animate-spin" />
              Looking for installed agents…
            </div>
          ) : (
            usable.map((a) =>
              option(
                { kind: "agent", agent: a },
                a.label,
                a.status === "found"
                  ? `${a.version ?? "Installed"} · ${a.path ?? ""}`
                  : a.status === "not_locked"
                    ? "Installed, but DH Studio can't switch its own tools off yet."
                    : (a.note ?? "Didn't answer --version"),
                <Bot className="size-4" />,
                a.status !== "found",
              ),
            )
          )}
          {option(
            { kind: "key" },
            "API key",
            "Anthropic, OpenAI, Gemini, or an OpenAI compatible server",
            <KeyRound className="size-4" />,
          )}
          {option(
            { kind: "custom" },
            "Another ACP agent",
            "Any agent that speaks the Agent Client Protocol",
            <Terminal className="size-4" />,
          )}
        </div>

        {choice?.kind === "key" && (
          <>
            <div className="flex flex-col gap-1.5">
              <span className="text-small">Provider</span>
              <div
                role="radiogroup"
                aria-label="Provider"
                className="flex flex-wrap gap-1.5"
              >
                {(Object.keys(AI_API_KINDS) as AiApiKind[]).map((k) => (
                  <button
                    key={k}
                    type="button"
                    role="radio"
                    aria-checked={api === k}
                    onClick={() => pick_api(k)}
                    className={cn(
                      "rounded-control text-small border px-2.5 py-1",
                      api === k
                        ? "border-primary bg-primary/5 text-foreground"
                        : "text-muted-foreground hover:bg-accent",
                    )}
                  >
                    {AI_API_KINDS[k].label}
                  </button>
                ))}
              </div>
            </div>
            {api === "openai_compat" && (
              <div className="flex flex-col gap-1.5">
                <Label htmlFor="ai-base-url" className="text-small">
                  Base URL
                </Label>
                <Input
                  id="ai-base-url"
                  placeholder="http://localhost:11434/v1"
                  value={base_url}
                  onChange={(e) => setBaseUrl(e.target.value)}
                />
              </div>
            )}
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="ai-key" className="text-small">
                {kind.key_optional
                  ? "API key (optional)"
                  : `${kind.label} API key`}
              </Label>
              <div className="relative">
                <KeyRound className="text-muted-foreground pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2" />
                <Input
                  id="ai-key"
                  type="password"
                  autoComplete="off"
                  className="pl-8"
                  placeholder={
                    has_key
                      ? "Saved. Paste a new one to replace it"
                      : kind.placeholder
                  }
                  value={key}
                  onChange={(e) => setKey(e.target.value)}
                />
              </div>
              <p className="text-caption text-muted-foreground">
                Sealed on this machine next to your saved passwords. It is never
                shown again.
              </p>
            </div>
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="ai-model" className="text-small">
                Model
              </Label>
              <Input
                id="ai-model"
                value={model}
                onChange={(e) => setModel(e.target.value)}
              />
            </div>
          </>
        )}

        {choice?.kind === "custom" && (
          <>
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="ai-command" className="text-small">
                Command
              </Label>
              <Input
                id="ai-command"
                placeholder="my-agent or /path/to/my-agent"
                value={command}
                onChange={(e) => setCommand(e.target.value)}
              />
            </div>
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="ai-args" className="text-small">
                Arguments
              </Label>
              <Input
                id="ai-args"
                placeholder="--acp"
                value={args}
                onChange={(e) => setArgs(e.target.value)}
              />
            </div>
          </>
        )}

        <div className="bg-muted/50 rounded-surface flex flex-col gap-2 border p-3">
          <div className="text-small text-foreground flex items-center gap-2 font-medium">
            <ShieldCheck className="text-success size-4" />
            What is sent to {sent_to}
          </div>
          <ul className="text-small text-muted-foreground list-disc space-y-1 pl-5">
            <li>Your question and the editor text you send with it.</li>
            <li>
              The schema: table, column and collection names with their types.
            </li>
            <li>
              On connections set to Schema and results, up to 50 rows from each
              read query it runs.
            </li>
            <li>Never passwords, hosts, SSH details or connection settings.</li>
          </ul>
          {choice?.kind !== "key" && (
            <p className="text-caption text-muted-foreground">
              An installed agent runs as the real program, under your own
              account and sign in, with its own tools and its own permission
              prompts. DH Studio starts it in a folder holding only its context
              files and guards its database tools: reads stay read only and
              every write waits for you. For Claude Code it also blocks reading
              or editing DH Studio&apos;s app data; Codex and Gemini CLI get no
              such block yet. The agent keeps its own history on disk, which can
              hold schema and query results.
            </p>
          )}
          <p className="text-caption text-muted-foreground">
            Each connection decides how much it sends. Production connections
            start at Schema only. Nothing is sent until you ask a question, and
            you can turn the assistant off in Settings → AI.
          </p>
        </div>

        {error && (
          <p role="alert" className="text-small text-destructive">
            {error}
          </p>
        )}
        <Button type="submit" disabled={!can_save || saving}>
          {saving && <Loader2 className="size-3.5 animate-spin" />}
          Turn on
        </Button>
      </form>
    </div>
  );
}
