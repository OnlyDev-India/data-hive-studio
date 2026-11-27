import type { ReactNode } from "react";
import { aiErrorCode, aiWriteResolve } from "@/shared/api";
import { useSqlRunGate } from "@/shared/hooks/use-sql-run-gate";
import { useWriteConfirm } from "@/shared/hooks/use-write-confirm";
import { isWriteMongo } from "@/shared/lib/write-detect";
import { useStudioStore } from "@/shared/store";
import {
  patchWrite,
  useAssistantStore,
  type AssistantStep,
  type AssistantWrite,
} from "@/shared/store/assistant";
import type { StepActions } from "../components/assistant-steps";

/** What the panel's steps do (spec 0026): open a read's full result in a
 *  normal result tab, and answer write cards. Run passes the same gate as
 *  the editor (bind variables, then the dangerous SQL and Production or
 *  Confirm before writes confirm, one dialog for both; Mongo gets the
 *  console's own write confirm). Cancelling the gate leaves the card
 *  waiting, so you can still Reject it. */
export function useStepActions({
  tabKey,
  connId,
  database,
  schema,
}: {
  tabKey: string;
  connId: string;
  database?: string;
  schema?: string;
}): { actions: StepActions; dialogs: ReactNode } {
  const kind = useStudioStore((s) => s.open.find((c) => c.id === connId)?.kind);
  const mongo = kind === "mongodb" || kind === "documentdb";
  const own_name = useStudioStore(
    (s) => s.open.find((c) => c.id === connId)?.name ?? "",
  );
  const sql_gate = useSqlRunGate(connId);
  const mongo_confirm = useWriteConfirm(connId);

  function setWrite(call_id: string, patch: Partial<AssistantWrite>) {
    useAssistantStore
      .getState()
      .patchConversation(tabKey, (c) =>
        patchWrite(c, call_id, (w) => ({ ...w, ...patch })),
      );
  }

  function sessionId(): string | null {
    return (
      useAssistantStore.getState().conversations[tabKey]?.session_id ?? null
    );
  }

  /** A card whose session is gone can't be answered any more. */
  function answerFailed(call_id: string, e: unknown) {
    const code = aiErrorCode(e);
    if (code === "no_pending_write" || code === "session_ended") {
      setWrite(call_id, { state: "stopped" });
    } else {
      setWrite(call_id, {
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
      const store = useStudioStore.getState();
      if (mongo) {
        store.openMongoConsole(
          connId,
          database ?? own_name,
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
          { database, schema },
          true,
        );
      }
    },
    async runWrite(step: AssistantStep) {
      const id = sessionId();
      if (!id) return setWrite(step.call_id, { state: "stopped" });
      const text = await gate(step.statement);
      if (text === null) return;
      setWrite(step.call_id, { state: "running" });
      try {
        await aiWriteResolve(id, step.call_id, "run", text);
      } catch (e) {
        answerFailed(step.call_id, e);
      }
    },
    async rejectWrite(step: AssistantStep) {
      const id = sessionId();
      if (!id) return setWrite(step.call_id, { state: "stopped" });
      try {
        await aiWriteResolve(id, step.call_id, "reject");
      } catch (e) {
        answerFailed(step.call_id, e);
      }
    },
  };

  return {
    actions,
    dialogs: (
      <>
        {sql_gate.dialogs}
        {mongo_confirm.dialog}
      </>
    ),
  };
}
