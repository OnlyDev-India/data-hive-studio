import {
  CircleAlert,
  ExternalLink,
  PanelRightOpen,
  PlugZap,
  Undo2,
} from "lucide-react";
import { Button } from "@/shared/components/ui/button";
import { aiCardAnswer, aiSettingUndo } from "@/shared/api/ai";
import { useAssistantChat, type ChatItem } from "@/shared/store/assistant-chat";
import { cn } from "@/shared/lib/utils";
import { showTab } from "../lib/app-actions";

type AppStepItem = Extract<ChatItem, { kind: "app_step" }>;
type ConnectCardItem = Extract<ChatItem, { kind: "connect_card" }>;

/** One line for an app action (spec 0029 AC-10, AC-21): Show focuses what
 *  it opened, Undo puts a changed setting back (AC-16). */
export function AppStepRow({ item }: { item: AppStepItem }) {
  const conn = item.target?.conn_id;
  const tab = item.target?.tab;

  async function undo() {
    const id = useAssistantChat.getState().sessionId;
    if (!id) return;
    const patch = useAssistantChat.getState().patchItem;
    patch(item.id, (i) => ({ ...i, undo: "running" }) as ChatItem);
    try {
      await aiSettingUndo(id, item.id);
      patch(item.id, (i) => ({ ...i, undo: "done" }) as ChatItem);
    } catch {
      patch(item.id, (i) => ({ ...i, undo: "available" }) as ChatItem);
    }
  }

  return (
    <div className="text-small text-muted-foreground flex items-center gap-2">
      {item.ok ? (
        <PanelRightOpen className="size-3.5 shrink-0" />
      ) : (
        <CircleAlert className="text-destructive size-3.5 shrink-0" />
      )}
      <span className="min-w-0 truncate">{item.label}</span>
      {item.ok && conn && tab && (
        <button
          type="button"
          className="text-foreground hover:bg-muted rounded-inset inline-flex shrink-0 items-center gap-1 px-1"
          onClick={() => showTab(conn, tab)}
        >
          <ExternalLink className="size-3" />
          Show
        </button>
      )}
      {item.undo && (
        <button
          type="button"
          disabled={item.undo !== "available"}
          className="text-foreground hover:bg-muted rounded-inset inline-flex shrink-0 items-center gap-1 px-1 disabled:opacity-60"
          onClick={() => void undo()}
        >
          <Undo2 className="size-3" />
          {item.undo === "done" ? "Undone" : "Undo"}
        </button>
      )}
    </div>
  );
}

/** The agent asks to open a saved connection (AC-17). It never connects on
 *  its own: Connect runs the normal connect, Cancel tells it no. */
export function ConnectCard({ item }: { item: ConnectCardItem }) {
  const c = item.card;
  const production = c.label?.toLowerCase() === "production";

  async function answer(decision: "connect" | "cancel") {
    const id = useAssistantChat.getState().sessionId;
    if (!id) return;
    useAssistantChat
      .getState()
      .patchItem(item.id, (i) =>
        i.kind === "connect_card"
          ? { ...i, state: decision === "connect" ? "connecting" : "closed" }
          : i,
      );
    await aiCardAnswer(id, item.id, decision).catch(() => {});
  }

  return (
    <div
      role="group"
      aria-label={`Connect to ${c.name}?`}
      className={cn(
        "rounded-control flex flex-col gap-2 border p-2",
        item.state === "open"
          ? production
            ? "border-destructive/50 bg-destructive/5"
            : "border-warning/50 bg-warning/10"
          : "bg-muted/40",
      )}
    >
      <div className="text-small text-foreground flex items-center gap-2 font-medium">
        <PlugZap className="size-3.5 shrink-0" />
        Wants to connect to {c.name}
      </div>
      <div className="text-caption text-muted-foreground flex flex-wrap items-center gap-x-2">
        <span>{c.engine}</span>
        {c.label && (
          <span
            className={cn(
              "rounded-inset px-1",
              production
                ? "bg-destructive/15 text-destructive font-medium"
                : "bg-muted text-foreground",
            )}
          >
            {c.label}
          </span>
        )}
      </div>
      {c.reason && <p className="text-small text-foreground">{c.reason}</p>}
      {item.state === "open" ? (
        <div className="flex items-center justify-end gap-2">
          <Button
            size="sm"
            variant="outline"
            onClick={() => void answer("cancel")}
          >
            Cancel
          </Button>
          <Button
            size="sm"
            variant={production ? "destructive" : "default"}
            onClick={() => void answer("connect")}
          >
            Connect
          </Button>
        </div>
      ) : (
        <p role="status" className="text-small text-muted-foreground">
          {item.state === "connecting" ? "Connecting…" : "Answered."}
        </p>
      )}
    </div>
  );
}
