import { useStudioStore } from "@/shared/store";
import type { AssistantWrite } from "@/shared/store/assistant";
import {
  useAssistantChat,
  type DbStepItem,
} from "@/shared/store/assistant-chat";
import { aiErrorCode, aiWriteResolve } from "@/shared/api";
import { useSqlRunGate } from "@/shared/hooks/use-sql-run-gate";
import { useWriteConfirm } from "@/shared/hooks/use-write-confirm";
import { isWriteMongo } from "@/shared/lib/write-detect";
import { StepRow, type StepActions } from "./assistant-steps";

/** A database tool call in the app wide chat (spec 0029): the 0026 step
 *  row with its grid, or a write card. Each step carries the connection it
 *  ran on, so Run goes through that connection's gate (bind values, then
 *  the dangerous SQL and Production confirms; Mongo gets the console's own
 *  write confirm). Cancelling the gate leaves the card waiting. */
export function ChatDbStep({ item }: { item: DbStepItem }) {
  const connId = item.conn_id ?? "";
  const database = item.database ?? undefined;
  const conn = useStudioStore((s) => s.open.find((c) => c.id === connId));
  const mongo = conn?.kind === "mongodb" || conn?.kind === "documentdb";
  const sql_gate = useSqlRunGate(connId);
  const mongo_confirm = useWriteConfirm(connId);

  function setWrite(patch: Partial<AssistantWrite>) {
    useAssistantChat.getState().patchWrite(item.id, patch);
  }

  /** A card whose session is gone can't be answered any more. */
  function answerFailed(e: unknown) {
    const code = aiErrorCode(e);
    if (code === "no_pending_write" || code === "session_ended") {
      setWrite({ state: "stopped" });
    } else {
      setWrite({
        state: "failed",
        error: e instanceof Error ? e.message : String(e),
      });
    }
  }

  async function gate(text: string): Promise<string | null> {
    if (!mongo) return (await sql_gate.gate([text]))?.[0] ?? null;
    const reason = mongo_confirm.env_reason;
    if (!reason || !isWriteMongo(text)) return text;
    const ok = await mongo_confirm.ask({
      items: [{ text, reasons: [reason] }],
      description: "The assistant wants to run this command:",
    });
    return ok ? text : null;
  }

  const actions: StepActions = {
    openRead(statement) {
      if (!conn) return;
      const store = useStudioStore.getState();
      if (mongo) {
        store.openMongoConsole(
          connId,
          database ?? conn.name,
          statement,
          undefined,
          undefined,
          true,
        );
      } else {
        store.openSql(
          connId,
          statement,
          undefined,
          undefined,
          { database },
          true,
        );
      }
      if (store.activeId !== connId) store.setActive(connId);
    },
    async runWrite(step) {
      const id = useAssistantChat.getState().sessionId;
      if (!id || !conn) return setWrite({ state: "stopped" });
      const text = await gate(step.statement);
      if (text === null) return;
      setWrite({ state: "running" });
      try {
        await aiWriteResolve(id, step.call_id, "run", text);
      } catch (e) {
        answerFailed(e);
      }
    },
    async rejectWrite(step) {
      const id = useAssistantChat.getState().sessionId;
      if (!id) return setWrite({ state: "stopped" });
      try {
        await aiWriteResolve(id, step.call_id, "reject");
      } catch (e) {
        answerFailed(e);
      }
    },
  };

  return (
    <>
      {conn && item.step.write?.state === "pending" && (
        <span className="text-caption text-muted-foreground -mb-3">
          On {conn.name}
          {database ? ` · ${database}` : ""}
        </span>
      )}
      <StepRow step={item.step} actions={actions} />
      {sql_gate.dialogs}
      {mongo_confirm.dialog}
    </>
  );
}
