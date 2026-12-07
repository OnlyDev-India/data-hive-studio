import { useEffect, useState } from "react";
import { ChevronDown, KeyRound, Loader2, Plus, Trash2 } from "lucide-react";
import {
  AI_API_KINDS,
  aiApiProvider,
  aiHistoryClear,
  aiKeyDelete,
  aiKeySet,
  aiListModels,
  aiProviderReady,
  aiSettingsGet,
  aiSettingsOf,
  aiSettingsSave,
  type AiApiKind,
  type AiModel,
  type AiProviderConfig,
  type AiSettings,
  type AiSettingsView,
} from "@/shared/api";
import {
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
  Input,
  Label,
} from "@/shared/components/ui";
import { Switch } from "@/shared/components/ui/switch";
import { useStudioStore } from "@/shared/store";
import { AgentCard, DetectedAgents } from "./ai-agents";
import { ConnectionAccess } from "./connection-access";

// Kept in step with TOOL_CALLS_RANGE and READ_TIMEOUT_RANGE in
// `src-tauri/src/ai/settings.rs`.
const TOOL_CALLS = { min: 5, max: 100 };
const READ_TIMEOUT = { min: 5, max: 300 };

function clamp(v: number, { min, max }: { min: number; max: number }) {
  return Math.min(max, Math.max(min, Math.round(v)));
}

function errorText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** Settings → AI (spec 0026, AC-2): turn the assistant on or off, manage
 *  providers and their keys, pick the default, and set the limits. Desktop
 *  only. A key goes into Rust and never comes back: the UI only knows
 *  `has_key`. */
export function AiSection() {
  const [view, setView] = useState<AiSettingsView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [adding_compat, setAddingCompat] = useState(false);
  // Opened from the chat's Off note: scroll to Connection access (AC-9).
  const toAccess = useStudioStore((s) => s.settingsSection === "ai");

  useEffect(() => {
    void aiSettingsGet()
      .then(setView)
      .catch((e) => setError(errorText(e)));
  }, []);

  async function save(patch: (s: AiSettings) => AiSettings) {
    if (!view) return;
    setError(null);
    try {
      setView(await aiSettingsSave(patch(aiSettingsOf(view))));
    } catch (e) {
      setError(errorText(e));
    }
  }

  if (!view) {
    return (
      <div className="text-muted-foreground flex items-center gap-2">
        {error ?? <Loader2 className="size-4 animate-spin" />}
      </div>
    );
  }

  const ready_ids = view.providers
    .filter((p) => aiProviderReady(view, p))
    .map((p) => p.id);
  const can_turn_on =
    !!view.default_provider_id && ready_ids.includes(view.default_provider_id);

  function add_provider(p: AiProviderConfig) {
    return save((s) => ({
      ...s,
      providers: [...s.providers, p],
      default_provider_id: s.default_provider_id ?? p.id,
    }));
  }

  return (
    <div className="flex h-full flex-col gap-6">
      <header>
        <h2 className="text-heading font-semibold">AI</h2>
        <p className="text-muted-foreground text-body mt-0.5">
          The query assistant in the editor. It is off until you turn it on, and
          each connection decides how much it may send.
        </p>
      </header>

      <div className="bg-muted/40 rounded-dialog flex items-start justify-between gap-4 border p-4">
        <div className="flex flex-col gap-1">
          <Label htmlFor="ai-enabled" className="text-body font-medium">
            Query assistant
          </Label>
          <p className="text-muted-foreground text-small">
            {can_turn_on || view.enabled
              ? "Turning it off ends every conversation at once."
              : "Add an installed agent or a provider with a key below, then turn it on."}
          </p>
        </div>
        <Switch
          id="ai-enabled"
          checked={view.enabled}
          disabled={!view.enabled && !can_turn_on}
          onCheckedChange={(checked) =>
            void save((s) => ({
              ...s,
              enabled: checked,
              setup_done: s.setup_done || checked,
            }))
          }
          className="mt-0.5"
        />
      </div>

      <section className="flex flex-col gap-3">
        <div className="flex items-center justify-between">
          <div>
            <h3 className="text-body font-medium">Providers</h3>
            <p className="text-muted-foreground text-small">
              The default one answers in new conversations. Keys are sealed on
              this machine next to your saved passwords.
            </p>
          </div>
          <AddApiProvider
            onPick={(api) =>
              api === "openai_compat"
                ? setAddingCompat(true)
                : void add_provider(aiApiProvider(api))
            }
          />
        </div>
        {adding_compat && (
          <AddCompatProvider
            onAdd={async (p) => {
              await add_provider(p);
              setAddingCompat(false);
            }}
            onCancel={() => setAddingCompat(false)}
          />
        )}
        {view.providers.length === 0 && !adding_compat ? (
          <p className="text-small text-muted-foreground rounded-dialog border border-dashed p-4">
            No providers yet. Add an installed agent below, or an API key.
          </p>
        ) : (
          view.providers.map((p) =>
            p.kind === "agent" ? (
              <AgentCard
                key={p.id}
                provider={p}
                is_default={view.default_provider_id === p.id}
                onSave={(next) =>
                  save((s) => ({
                    ...s,
                    providers: s.providers.map((x) =>
                      x.id === p.id ? next : x,
                    ),
                  }))
                }
                onMakeDefault={() =>
                  save((s) => ({ ...s, default_provider_id: p.id }))
                }
                onRemove={() =>
                  save((s) => ({
                    ...s,
                    providers: s.providers.filter((x) => x.id !== p.id),
                    default_provider_id:
                      s.default_provider_id === p.id
                        ? null
                        : s.default_provider_id,
                  }))
                }
              />
            ) : (
              <ProviderCard
                key={p.id}
                provider={p}
                has_key={!!view.has_key[p.id]}
                enabled={view.enabled}
                ready={aiProviderReady(view, p)}
                is_default={view.default_provider_id === p.id}
                onSave={(next) =>
                  save((s) => ({
                    ...s,
                    providers: s.providers.map((x) =>
                      x.id === p.id ? next : x,
                    ),
                  }))
                }
                onMakeDefault={() =>
                  save((s) => ({ ...s, default_provider_id: p.id }))
                }
                onRemove={() =>
                  // Removing the default clears it; Rust drops the key too.
                  save((s) => ({
                    ...s,
                    providers: s.providers.filter((x) => x.id !== p.id),
                    default_provider_id:
                      s.default_provider_id === p.id
                        ? null
                        : s.default_provider_id,
                  }))
                }
                onKeyChanged={() => void aiSettingsGet().then(setView)}
              />
            ),
          )
        )}
      </section>

      <DetectedAgents
        providers={view.providers}
        onAdd={(p) => void add_provider(p)}
      />

      <ConnectionAccess scrollIntoView={toAccess} />

      <section className="flex flex-col gap-3">
        <h3 className="text-body font-medium">Limits</h3>
        <div className="grid grid-cols-2 gap-3">
          <NumberSetting
            id="ai-max-tool-calls"
            label="Tool calls per task"
            hint={`Stops a task after this many lookups and reads (${TOOL_CALLS.min} to ${TOOL_CALLS.max}).`}
            value={view.max_tool_calls}
            range={TOOL_CALLS}
            onCommit={(v) => save((s) => ({ ...s, max_tool_calls: v }))}
          />
          <NumberSetting
            id="ai-read-timeout"
            label="Read timeout (seconds)"
            hint={`Cancels a read the assistant runs after this long (${READ_TIMEOUT.min} to ${READ_TIMEOUT.max}).`}
            value={view.read_timeout_secs}
            range={READ_TIMEOUT}
            onCommit={(v) => save((s) => ({ ...s, read_timeout_secs: v }))}
          />
        </div>
      </section>

      <ClearHistory />

      {error && (
        <p role="alert" className="text-small text-destructive">
          {error}
        </p>
      )}
    </div>
  );
}

/** Clear history (spec 0029 AC-31): asks once, then deletes the saved API
 *  key chats and the assistant's own agent sessions. */
function ClearHistory() {
  const [confirming, setConfirming] = useState(false);
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState<string | null>(null);
  const [failed, setFailed] = useState<string | null>(null);

  async function clear() {
    setBusy(true);
    setFailed(null);
    try {
      const r = await aiHistoryClear();
      setDone(
        r.deleted === 1 ? "Deleted 1 chat." : `Deleted ${r.deleted} chats.`,
      );
      setConfirming(false);
    } catch (e) {
      setFailed(errorText(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="flex flex-col gap-2">
      <h3 className="text-body font-medium">History</h3>
      <p className="text-small text-muted-foreground">
        Past assistant chats: API key chats DH Studio saved (never with result
        rows), and the sessions installed agents keep for the assistant. Your
        other projects' sessions are never touched.
      </p>
      {confirming ? (
        <div className="flex items-center gap-2">
          <span className="text-small">Delete every assistant chat?</span>
          <Button
            size="sm"
            variant="destructive"
            disabled={busy}
            onClick={() => void clear()}
          >
            {busy && <Loader2 className="size-3.5 motion-safe:animate-spin" />}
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
      ) : (
        <Button
          size="sm"
          variant="outline"
          className="self-start"
          onClick={() => {
            setDone(null);
            setConfirming(true);
          }}
        >
          <Trash2 className="size-3.5" />
          Clear history
        </Button>
      )}
      {done && <p className="text-small text-muted-foreground">{done}</p>}
      {failed && (
        <p role="alert" className="text-small text-destructive">
          {failed}
        </p>
      )}
    </section>
  );
}

function NumberSetting({
  id,
  label,
  hint,
  value,
  range,
  onCommit,
}: {
  id: string;
  label: string;
  hint: string;
  value: number;
  range: { min: number; max: number };
  onCommit: (v: number) => void;
}) {
  const [draft, setDraft] = useState(String(value));
  function commit() {
    const n = Number(draft);
    if (!Number.isFinite(n) || draft.trim() === "") {
      setDraft(String(value));
      return;
    }
    const v = clamp(n, range);
    setDraft(String(v));
    if (v !== value) onCommit(v);
  }
  return (
    <div className="bg-muted/40 rounded-dialog flex flex-col gap-1.5 border p-4">
      <Label htmlFor={id} className="text-small font-medium">
        {label}
      </Label>
      <Input
        id={id}
        type="number"
        inputMode="numeric"
        className="w-28"
        value={draft}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={commit}
        onKeyDown={(e) => e.key === "Enter" && commit()}
      />
      <p className="text-caption text-muted-foreground">{hint}</p>
    </div>
  );
}

/** The API key providers you can add. An OpenAI compatible one asks for
 *  its base URL and model first. */
function AddApiProvider({ onPick }: { onPick: (api: AiApiKind) => void }) {
  return (
    <DropdownMenu>
      <DropdownMenuTrigger
        render={
          <Button variant="outline" size="sm">
            <Plus className="size-3.5" />
            Add API key
            <ChevronDown className="size-3.5" />
          </Button>
        }
      />
      <DropdownMenuContent align="end">
        {(Object.keys(AI_API_KINDS) as AiApiKind[]).map((api) => (
          <DropdownMenuItem key={api} onClick={() => onPick(api)}>
            {AI_API_KINDS[api].label}
          </DropdownMenuItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

function AddCompatProvider({
  onAdd,
  onCancel,
}: {
  onAdd: (p: AiProviderConfig) => Promise<void>;
  onCancel: () => void;
}) {
  const [label, setLabel] = useState("");
  const [base_url, setBaseUrl] = useState("");
  const [model, setModel] = useState("");
  const [busy, setBusy] = useState(false);
  const ok = /^https?:\/\/\S+$/.test(base_url.trim()) && !!model.trim();
  return (
    <div className="bg-muted/40 rounded-dialog flex flex-col gap-3 border p-4">
      <span className="text-body font-medium">OpenAI compatible server</span>
      <div className="grid grid-cols-3 gap-3">
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="compat-label" className="text-small">
            Name
          </Label>
          <Input
            id="compat-label"
            placeholder="Local model"
            value={label}
            onChange={(e) => setLabel(e.target.value)}
          />
        </div>
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="compat-url" className="text-small">
            Base URL
          </Label>
          <Input
            id="compat-url"
            placeholder="http://localhost:11434/v1"
            value={base_url}
            onChange={(e) => setBaseUrl(e.target.value)}
          />
        </div>
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="compat-model" className="text-small">
            Model
          </Label>
          <Input
            id="compat-model"
            value={model}
            onChange={(e) => setModel(e.target.value)}
          />
        </div>
      </div>
      <p className="text-caption text-muted-foreground">
        Any server that speaks the OpenAI Chat Completions API. A key is
        optional; add one on the card after this.
      </p>
      <div className="flex gap-2">
        <Button
          size="sm"
          disabled={!ok || busy}
          onClick={() => {
            setBusy(true);
            void onAdd(
              aiApiProvider("openai_compat", {
                label: label.trim(),
                base_url: base_url.trim(),
                model: model.trim(),
              }),
            ).finally(() => setBusy(false));
          }}
        >
          Add
        </Button>
        <Button size="sm" variant="ghost" onClick={onCancel}>
          Cancel
        </Button>
      </div>
    </div>
  );
}

/** The provider's own models for the Model field. Fetched only while the
 *  assistant is on (nothing reaches a provider before that, AC-1) and the
 *  provider is ready. */
function useModels(
  provider: AiProviderConfig,
  enabled: boolean,
  ready: boolean,
) {
  const [models, setModels] = useState<AiModel[]>([]);
  const [failed, setFailed] = useState<string | null>(null);
  const [nonce, setNonce] = useState(0);
  const { id, base_url } = provider;
  useEffect(() => {
    if (!enabled || !ready) return;
    let live = true;
    void aiListModels(id)
      .then((r) => {
        if (!live) return;
        setModels(r.models);
        setFailed(null);
      })
      .catch((e) => {
        if (!live) return;
        setModels([]);
        setFailed(errorText(e));
      });
    return () => {
      live = false;
    };
  }, [id, base_url, enabled, ready, nonce]);
  return { models, failed, reload: () => setNonce((n) => n + 1) };
}

/** A model list error in words (`key_rejected: …`, `unreachable: …`). */
function modelsError(e: string): string {
  const code = e.split(":")[0].trim();
  if (code === "key_rejected") return "The provider rejected this key.";
  if (code === "unreachable")
    return "Couldn't reach the provider to list its models.";
  return "Couldn't list the provider's models.";
}

function ProviderCard({
  provider,
  has_key,
  enabled,
  ready,
  is_default,
  onSave,
  onMakeDefault,
  onRemove,
  onKeyChanged,
}: {
  provider: AiProviderConfig;
  has_key: boolean;
  enabled: boolean;
  ready: boolean;
  is_default: boolean;
  onSave: (next: AiProviderConfig) => Promise<void>;
  onMakeDefault: () => Promise<void>;
  onRemove: () => Promise<void>;
  onKeyChanged: () => void;
}) {
  const kind = AI_API_KINDS[provider.api ?? "anthropic"];
  const compat = provider.api === "openai_compat";
  const [key, setKey] = useState("");
  const [model, setModel] = useState(provider.model ?? "");
  const [base_url, setBaseUrl] = useState(provider.base_url ?? "");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const { models, failed, reload } = useModels(provider, enabled, ready);

  async function run(f: () => Promise<void>) {
    setBusy(true);
    setError(null);
    try {
      await f();
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  }

  /** After a new key, preselect the provider's default when the current
   *  model isn't one it offers. */
  async function after_key() {
    onKeyChanged();
    if (!enabled) return;
    try {
      const r = await aiListModels(provider.id);
      const m = provider.model ?? "";
      if (r.default && !r.models.some((x) => x.id === m)) {
        setModel(r.default);
        await onSave({ ...provider, model: r.default });
      }
    } catch {
      // The card shows the list error once it reloads.
    }
    reload();
  }

  return (
    <div className="bg-muted/40 rounded-dialog flex flex-col gap-3 border p-4">
      <div className="flex items-center gap-2">
        <span className="text-body font-medium">{provider.label}</span>
        <span className="text-caption text-muted-foreground">
          {compat ? "OpenAI compatible" : "API key"}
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
          title="Remove provider and its key"
          disabled={busy}
          onClick={() => void run(onRemove)}
        >
          <Trash2 className="size-3.5" />
        </Button>
      </div>

      {compat && (
        <div className="flex flex-col gap-1.5">
          <Label htmlFor={`url-${provider.id}`} className="text-small">
            Base URL
          </Label>
          <Input
            id={`url-${provider.id}`}
            value={base_url}
            onChange={(e) => setBaseUrl(e.target.value)}
            onBlur={() => {
              const u = base_url.trim();
              if (!u) setBaseUrl(provider.base_url ?? "");
              else if (u !== provider.base_url)
                void run(() => onSave({ ...provider, base_url: u }));
            }}
          />
        </div>
      )}

      <div className="grid grid-cols-2 gap-3">
        <div className="flex flex-col gap-1.5">
          <Label htmlFor={`key-${provider.id}`} className="text-small">
            {kind.key_optional ? "Key (optional)" : "Key"}
          </Label>
          <div className="flex gap-1.5">
            <div className="relative flex-1">
              <KeyRound className="text-muted-foreground pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2" />
              <Input
                id={`key-${provider.id}`}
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
            <Button
              size="sm"
              className="h-7"
              disabled={busy || !key.trim()}
              onClick={() =>
                void run(async () => {
                  await aiKeySet(provider.id, key.trim());
                  setKey("");
                  await after_key();
                })
              }
            >
              Save
            </Button>
          </div>
          <p className="text-caption text-muted-foreground">
            {has_key ? (
              <>
                A key is saved.{" "}
                <button
                  type="button"
                  className="text-foreground underline underline-offset-2"
                  disabled={busy}
                  onClick={() =>
                    void run(async () => {
                      await aiKeyDelete(provider.id);
                      onKeyChanged();
                    })
                  }
                >
                  Delete it
                </button>
              </>
            ) : kind.key_optional ? (
              "No key. Fine for a server that needs none."
            ) : (
              "No key saved yet."
            )}
          </p>
        </div>
        <div className="flex flex-col gap-1.5">
          <Label htmlFor={`model-${provider.id}`} className="text-small">
            Model
          </Label>
          <Input
            id={`model-${provider.id}`}
            list={models.length ? `models-${provider.id}` : undefined}
            value={model}
            onChange={(e) => setModel(e.target.value)}
            onBlur={() => {
              const m = model.trim();
              if (!m) setModel(provider.model ?? "");
              else if (m !== provider.model)
                void run(() => onSave({ ...provider, model: m }));
            }}
          />
          {models.length > 0 && (
            <datalist id={`models-${provider.id}`}>
              {models.map((m) => (
                <option key={m.id} value={m.id}>
                  {m.label}
                </option>
              ))}
            </datalist>
          )}
          <p className="text-caption text-muted-foreground">
            {failed
              ? modelsError(failed)
              : models.length
                ? `${models.length} models offered. Pick one or type its id.`
                : enabled
                  ? "The provider's models show here once it is ready."
                  : "The provider's models show here once the assistant is on."}
          </p>
        </div>
      </div>
      {error && (
        <p role="alert" className="text-small text-destructive">
          {error}
        </p>
      )}
    </div>
  );
}
