import { useCallback, useEffect, useRef, useState } from "react";
import { Check, ChevronDown, Search } from "lucide-react";
import {
  AI_ACCESS_HINTS,
  AI_ACCESS_LABELS,
  aiAccessList,
  aiAccessSet,
  aiErrorCode,
  prettyKind,
  type AiAccess,
  type AiAccessList,
  type AiAccessRow,
  type AiUnsavedRow,
  type DbKind,
} from "@/shared/api";
import { AiProductionConfirm } from "@/shared/components/ai-production-confirm";
import {
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  Input,
} from "@/shared/components/ui";
import { useStudioStore } from "@/shared/store";

/** More rows than this shows the filter box (spec 0031 AC-6). */
export const FILTER_PAST = 8;

const LEVELS: AiAccess[] = ["off", "schema", "schema_results"];

/** What an unset entry gets from its label (0026 AC-12). */
function labelRule(production: boolean): AiAccess {
  return production ? "schema" : "schema_results";
}

function engineName(kind: string): string {
  return prettyKind(kind as DbKind) ?? kind;
}

/** The level as a row shows it (AC-1). */
export function levelText(level: AiAccess, explicit: boolean): string {
  return explicit
    ? AI_ACCESS_LABELS[level]
    : `Follows label (${AI_ACCESS_LABELS[level]})`;
}

/** The note naming other saved entries on the same target (AC-4), or null
 *  when there are none. */
export function siblingNote(row: AiAccessRow): string | null {
  if (row.siblings.length === 0) return null;
  const names = row.siblings.map(
    (s) => `${s.name} (${AI_ACCESS_LABELS[s.level]})`,
  );
  const list =
    names.length === 1
      ? names[0]
      : `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;
  const same = row.kind === "sqlite" ? "Same file as" : "Same server as";
  return `${same} ${list}, the stricter level applies.`;
}

/** Case insensitive match on name, engine and label (AC-6). */
export function filterAccessRows<
  T extends { name: string; kind: string; label: string | null },
>(rows: T[], query: string): T[] {
  const q = query.trim().toLowerCase();
  if (!q) return rows;
  return rows.filter((r) =>
    [r.name, r.kind, engineName(r.kind), r.label ?? ""].some((v) =>
      v.toLowerCase().includes(q),
    ),
  );
}

/** Settings → AI "Connection access" (spec 0031 AC-1 to AC-8): every saved
 *  connection's level, with Follow label, plus open connections that aren't
 *  saved. It reads and writes local files only, so it works with the
 *  assistant off. Rust still checks the level on every tool call; nothing
 *  here is trusted for access. */
export function ConnectionAccess({
  scrollIntoView,
}: {
  scrollIntoView?: boolean;
}) {
  const [list, setList] = useState<AiAccessList | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const ref = useRef<HTMLElement>(null);
  // Unsaved rows come and go with the open connections (AC-5).
  const openKey = useStudioStore((s) => s.open.map((c) => c.id).join("\n"));

  const reload = useCallback(() => {
    void aiAccessList()
      .then(setList)
      .catch((e) => setError(e instanceof Error ? e.message : String(e)));
  }, []);
  useEffect(reload, [reload, openKey]);

  // Opened from the chat's Off note: bring the list into view once.
  const loaded = list !== null;
  useEffect(() => {
    if (scrollIntoView && loaded)
      ref.current?.scrollIntoView({ block: "start", behavior: "smooth" });
  }, [scrollIntoView, loaded]);

  const total = list ? list.saved.length + list.unsaved.length : 0;
  const filtering = total > FILTER_PAST;
  const saved = list
    ? filterAccessRows(list.saved, filtering ? query : "")
    : [];
  const unsaved = list
    ? filterAccessRows(list.unsaved, filtering ? query : "")
    : [];

  return (
    <section
      ref={ref}
      aria-labelledby="ai-connection-access"
      className="flex scroll-mt-4 flex-col gap-3"
    >
      <div>
        <h3 id="ai-connection-access" className="text-body font-medium">
          Connection access
        </h3>
        <p className="text-muted-foreground text-small">
          What each connection may send to the assistant. A connection that
          follows its label sends Schema only when labeled Production.
        </p>
      </div>

      {filtering && (
        <div className="relative">
          <Search className="text-muted-foreground pointer-events-none absolute top-1/2 left-2 size-3.5 -translate-y-1/2" />
          <Input
            aria-label="Filter connections"
            placeholder="Filter by name, engine or label"
            className="h-7 pl-7"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />
        </div>
      )}

      {!list ? (
        error && (
          <p role="alert" className="text-small text-destructive">
            {error}
          </p>
        )
      ) : total === 0 ? (
        <p className="text-small text-muted-foreground rounded-dialog border border-dashed p-4">
          No saved connections yet. Save one to set what it may send.
        </p>
      ) : saved.length + unsaved.length === 0 ? (
        <p className="text-small text-muted-foreground rounded-dialog border border-dashed p-4">
          No connections match
        </p>
      ) : (
        <ul className="rounded-dialog divide-y border">
          {saved.map((row) => (
            <SavedRow
              key={row.name}
              row={row}
              provider={list.provider_label}
              onChanged={reload}
            />
          ))}
          {unsaved.map((row) => (
            <UnsavedRowView key={row.conn_id} row={row} />
          ))}
        </ul>
      )}
    </section>
  );
}

function RowHead({
  name,
  kind,
  label,
}: {
  name: string;
  kind: string;
  label: string | null;
}) {
  return (
    <span className="flex min-w-0 flex-col">
      <span className="text-small text-foreground truncate font-medium">
        {name}
      </span>
      <span className="text-caption text-muted-foreground truncate">
        {engineName(kind)}
        {label && ` · ${label}`}
      </span>
    </span>
  );
}

function SavedRow({
  row,
  provider,
  onChanged,
}: {
  row: AiAccessRow;
  provider: string | null;
  onChanged: () => void;
}) {
  const [confirming, setConfirming] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const note = siblingNote(row);
  const rule = labelRule(row.production);

  async function apply(level: AiAccess | null, ack: boolean) {
    setError(null);
    try {
      await aiAccessSet(row.name, level, ack);
      setConfirming(false);
      onChanged();
    } catch (e) {
      if (aiErrorCode(e) === "needs_production_ack") setConfirming(true);
      else setError(e instanceof Error ? e.message : String(e));
    }
  }

  return (
    <li className="flex flex-col gap-1 px-3 py-2">
      <div className="flex items-center justify-between gap-3">
        <RowHead name={row.name} kind={row.kind} label={row.label} />
        <DropdownMenu>
          <DropdownMenuTrigger
            render={
              <Button
                variant="outline"
                size="sm"
                className="text-caption h-7 shrink-0 gap-1"
                aria-label={`AI access for ${row.name}`}
              >
                {levelText(row.level, row.explicit)}
                <ChevronDown className="size-3" />
              </Button>
            }
          />
          <DropdownMenuContent align="end" className="w-64">
            <DropdownMenuGroup>
              <LevelItem
                checked={!row.explicit}
                title="Follow label"
                hint={`Uses the label rule: ${AI_ACCESS_LABELS[rule]}.`}
                onPick={() => void apply(null, false)}
              />
              <DropdownMenuSeparator />
              {LEVELS.map((level) => (
                <LevelItem
                  key={level}
                  checked={row.explicit && row.level === level}
                  title={AI_ACCESS_LABELS[level]}
                  hint={AI_ACCESS_HINTS[level]}
                  onPick={() => void apply(level, false)}
                />
              ))}
            </DropdownMenuGroup>
          </DropdownMenuContent>
        </DropdownMenu>
      </div>
      {note && <p className="text-caption text-muted-foreground">{note}</p>}
      {error && (
        <p role="alert" className="text-caption text-destructive">
          {error}
        </p>
      )}
      <AiProductionConfirm
        open={confirming}
        provider={provider}
        onCancel={() => setConfirming(false)}
        onAllow={() => void apply("schema_results", true)}
      />
    </li>
  );
}

function LevelItem({
  checked,
  title,
  hint,
  onPick,
}: {
  checked: boolean;
  title: string;
  hint: string;
  onPick: () => void;
}) {
  return (
    <DropdownMenuItem onClick={onPick} className="items-start">
      <Check
        className={`mt-0.5 size-3.5 shrink-0 ${checked ? "" : "invisible"}`}
      />
      <span className="flex flex-col">
        <span className="text-small">{title}</span>
        <span className="text-caption text-muted-foreground">{hint}</span>
      </span>
    </DropdownMenuItem>
  );
}

function UnsavedRowView({ row }: { row: AiUnsavedRow }) {
  return (
    <li className="flex items-center justify-between gap-3 px-3 py-2">
      <RowHead name={row.name} kind={row.kind} label={row.label} />
      <span className="text-caption text-muted-foreground shrink-0">
        Not saved, follows its label ({AI_ACCESS_LABELS[row.level]})
      </span>
    </li>
  );
}
