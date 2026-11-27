import { useState } from "react";
import {
  Ban,
  Check,
  ChevronRight,
  Clock,
  ExternalLink,
  Loader2,
  PenLine,
  Play,
  X,
} from "lucide-react";
import type { AiReadPreview } from "@/shared/api";
import type { AssistantStep } from "@/shared/store/assistant";
import { Button } from "@/shared/components/ui";
import { cn } from "@/shared/lib/utils";

/** What the steps can ask the panel to do. */
export interface StepActions {
  /** Opens the read's full result in a normal result tab. */
  openRead: (statement: string) => void;
  runWrite: (step: AssistantStep) => void;
  rejectWrite: (step: AssistantStep) => void;
}

function isReadPreview(v: unknown): v is AiReadPreview {
  return (
    !!v &&
    typeof v === "object" &&
    Array.isArray((v as AiReadPreview).columns) &&
    Array.isArray((v as AiReadPreview).rows)
  );
}

function errorOf(v: unknown): string | null {
  return v && typeof v === "object" && "error" in v
    ? String((v as { error: unknown }).error)
    : null;
}

function StatusIcon({ step }: { step: AssistantStep }) {
  switch (step.status) {
    case "running":
      return (
        <Loader2 className="text-muted-foreground size-3.5 shrink-0 animate-spin" />
      );
    case "ok":
      return <Check className="text-success size-3.5 shrink-0" />;
    case "refused":
      return <Ban className="text-warning size-3.5 shrink-0" />;
    case "timeout":
      return <Clock className="text-warning size-3.5 shrink-0" />;
    default:
      return <X className="text-destructive size-3.5 shrink-0" />;
  }
}

const STATUS_LABEL: Record<AssistantStep["status"], string> = {
  running: "Running",
  ok: "Done",
  refused: "Refused, nothing was run",
  failed: "Failed",
  timeout: "Timed out and cancelled",
};

/** The rows the model was sent, at most 50, in a small grid. */
function ReadGrid({
  preview,
  onOpen,
}: {
  preview: AiReadPreview;
  onOpen: () => void;
}) {
  const shown = preview.rows.length;
  return (
    <div className="flex flex-col border-t">
      {preview.columns.length > 0 && (
        <div className="max-h-48 overflow-auto">
          <table className="text-caption w-full border-collapse font-mono">
            <thead className="bg-muted sticky top-0">
              <tr>
                {preview.columns.map((c, i) => (
                  <th
                    key={i}
                    className="text-muted-foreground border-b px-2 py-1 text-left font-medium whitespace-nowrap"
                  >
                    {c}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {preview.rows.map((row, r) => (
                <tr key={r} className="border-b last:border-b-0">
                  {preview.columns.map((_, c) => {
                    const cell = row[c] ?? null;
                    return (
                      <td
                        key={c}
                        title={cell ?? "NULL"}
                        className={cn(
                          "max-w-[16ch] truncate px-2 py-0.5 whitespace-nowrap",
                          cell === null
                            ? "text-muted-foreground italic"
                            : "text-foreground",
                        )}
                      >
                        {cell ?? "NULL"}
                      </td>
                    );
                  })}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      <div className="text-caption text-muted-foreground flex items-center gap-2 border-t px-2 py-1">
        <span className="min-w-0 flex-1 truncate tabular-nums">
          {preview.truncated
            ? `${shown} of ${preview.total_rows.toLocaleString()} rows sent`
            : `${preview.total_rows.toLocaleString()} row${preview.total_rows === 1 ? "" : "s"}`}
        </span>
        <Button
          variant="ghost"
          size="sm"
          className="text-caption h-5 px-2"
          onClick={onOpen}
        >
          <ExternalLink className="size-3" />
          Open in tab
        </Button>
      </div>
    </div>
  );
}

/** One tool call: collapsible, with the tool, the statement, the status and
 *  the time taken. A read also shows its result grid (AC-9). */
export function StepRow({
  step,
  actions,
}: {
  step: AssistantStep;
  actions: StepActions;
}) {
  const [open, setOpen] = useState(false);
  if (step.write) return <WriteCard step={step} actions={actions} />;
  if (step.agent) return <AgentToolRow step={step} />;
  const error = errorOf(step.preview);
  const read =
    step.tool === "run_read_query" &&
    step.status === "ok" &&
    isReadPreview(step.preview)
      ? step.preview
      : null;
  const is_read = step.tool === "run_read_query";
  return (
    <div className="rounded-control border">
      <button
        type="button"
        onClick={() => setOpen((v) => !v)}
        aria-expanded={open}
        className="hover:bg-accent text-small rounded-control flex w-full items-center gap-2 px-2 py-1 text-left"
      >
        <ChevronRight
          className={cn(
            "text-muted-foreground size-3 shrink-0 transition-transform",
            open && "rotate-90",
          )}
        />
        <StatusIcon step={step} />
        <span className="sr-only">{STATUS_LABEL[step.status]}:</span>
        <span className="text-foreground min-w-0 flex-1 truncate font-mono">
          {step.statement}
        </span>
        {step.elapsed_ms !== undefined && (
          <span className="text-caption text-muted-foreground shrink-0 tabular-nums">
            {step.elapsed_ms} ms
          </span>
        )}
      </button>
      {open && (
        <div className="text-caption text-muted-foreground flex flex-col gap-1 border-t px-2 py-1.5">
          <span>
            Tool <span className="text-foreground font-mono">{step.tool}</span>
            {" · "}
            {STATUS_LABEL[step.status]}
          </span>
          {is_read && (
            <pre className="bg-muted text-foreground rounded-inset overflow-x-auto p-1.5 font-mono whitespace-pre-wrap">
              {step.statement}
            </pre>
          )}
        </div>
      )}
      {error && (
        <p
          className={cn(
            "text-caption border-t px-2 py-1",
            step.status === "refused" || step.status === "timeout"
              ? "text-warning-dark"
              : "text-destructive",
          )}
        >
          {error}
        </p>
      )}
      {read && (
        <ReadGrid
          preview={read}
          onOpen={() => actions.openRead(step.statement)}
        />
      )}
    </div>
  );
}

/** One of an installed agent's own tools, from its log (spec 0027 AC-6):
 *  the tool, its short input and its status. It ran in the CLI under the
 *  agent's own permission prompts, not through DH Studio. */
function AgentToolRow({ step }: { step: AssistantStep }) {
  const [open, setOpen] = useState(false);
  return (
    <div className="rounded-control border border-dashed">
      <button
        type="button"
        onClick={() => setOpen((v) => !v)}
        aria-expanded={open}
        className="hover:bg-accent text-small rounded-control flex w-full items-center gap-2 px-2 py-1 text-left"
      >
        <ChevronRight
          className={cn(
            "text-muted-foreground size-3 shrink-0 transition-transform",
            open && "rotate-90",
          )}
        />
        <StatusIcon step={step} />
        <span className="sr-only">{STATUS_LABEL[step.status]}:</span>
        <span className="text-muted-foreground shrink-0 font-mono">
          {step.tool}
        </span>
        <span className="text-foreground min-w-0 flex-1 truncate font-mono">
          {step.statement}
        </span>
      </button>
      {open && (
        <div className="text-caption text-muted-foreground flex flex-col gap-1 border-t px-2 py-1.5">
          <span>
            The agent&apos;s own tool{" · "}
            {STATUS_LABEL[step.status]}
          </span>
          {step.statement && (
            <pre className="bg-muted text-foreground rounded-inset overflow-x-auto p-1.5 font-mono whitespace-pre-wrap">
              {step.statement}
            </pre>
          )}
        </div>
      )}
    </div>
  );
}

/** A write the agent wants (AC-11): the exact statement and its reason.
 *  Run goes through the same gate as the editor; nothing runs before. */
function WriteCard({
  step,
  actions,
}: {
  step: AssistantStep;
  actions: StepActions;
}) {
  const w = step.write;
  if (!w) return null;
  const done = w.state !== "pending" && w.state !== "running";
  return (
    <div
      role="group"
      aria-label="Write waiting for you"
      className={cn(
        "rounded-control flex flex-col gap-2 border p-2",
        w.state === "pending"
          ? "border-warning/50 bg-warning/10"
          : "bg-muted/40",
      )}
    >
      <div className="text-small text-foreground flex items-center gap-2 font-medium">
        <PenLine className="text-warning size-3.5 shrink-0" />
        {w.state === "pending" ? "Wants to run a write" : "Write"}
      </div>
      {w.reason && <p className="text-small text-foreground">{w.reason}</p>}
      <pre className="bg-background text-small text-foreground rounded-inset max-h-40 overflow-auto border p-2 font-mono whitespace-pre-wrap">
        {step.statement}
      </pre>
      {w.state === "pending" && (
        <div className="flex items-center justify-end gap-2">
          <Button
            size="sm"
            variant="outline"
            onClick={() => actions.rejectWrite(step)}
          >
            Reject
          </Button>
          <Button
            size="sm"
            variant="warning"
            onClick={() => actions.runWrite(step)}
          >
            <Play className="size-3" />
            Run
          </Button>
        </div>
      )}
      {w.state === "running" && (
        <div className="text-small text-muted-foreground flex items-center gap-2">
          <Loader2 className="size-3.5 animate-spin" />
          Running…
        </div>
      )}
      {done && (
        <p
          role="status"
          className={cn(
            "text-small",
            w.state === "ran"
              ? "text-success"
              : w.state === "failed"
                ? "text-destructive"
                : "text-muted-foreground",
          )}
        >
          {w.state === "ran"
            ? `Ran · ${w.rows_affected ?? 0} row${w.rows_affected === 1 ? "" : "s"} affected`
            : w.state === "rejected"
              ? "Rejected. Nothing was run."
              : w.state === "stopped"
                ? "Cancelled. Nothing was run."
                : `Failed: ${w.error ?? "unknown error"}`}
        </p>
      )}
    </div>
  );
}
