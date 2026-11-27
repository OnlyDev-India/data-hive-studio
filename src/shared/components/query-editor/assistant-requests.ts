// Cmd+K, Explain and Fix with AI from an editor tab (spec 0029 AC-32). The
// editor builds the message from its own tab, opens the app wide panel and
// leaves the message in the chat store; the panel sends it once its session
// is ready, or queues it while the agent works. The query editor never
// imports `features/assistant`: this file and the store are the bridge.
import type { AiOutgoing } from "@/shared/api/ai";
import { useStudioStore } from "@/shared/store";
import { useAssistantChat } from "@/shared/store/assistant-chat";
import { editorHandle, lastRunFailure } from "./handles";

export type EditorAiMode = "cmdk" | "explain" | "fix";

/** The message for `mode` on the editor tab `tabKey`, or why it can't go. */
export function editorRequest(
  mode: EditorAiMode,
  tabKey: string,
  text = "",
): { ok: true; out: AiOutgoing } | { ok: false; error: string } {
  if (mode === "fix") {
    const failure = lastRunFailure(tabKey);
    if (!failure)
      return { ok: false, error: "This tab has no failed run to fix." };
    return {
      ok: true,
      out: {
        text,
        mode,
        tab_id: tabKey,
        statement: failure.statement,
        last_error: failure.error,
      },
    };
  }
  const editor = editorHandle(tabKey);
  const editorText =
    editor?.getText() ?? useStudioStore.getState().sqlSeeds[tabKey] ?? "";
  const selection = editor?.getSelectionText() ?? "";
  if (mode === "cmdk" && !text.trim())
    return { ok: false, error: "Say what you want written or changed." };
  if (mode === "explain" && !editorText.trim() && !selection.trim())
    return { ok: false, error: "This editor tab is empty." };
  return {
    ok: true,
    out: {
      text,
      mode,
      tab_id: tabKey,
      editor_text: editorText,
      ...(selection.trim() ? { selection } : {}),
    },
  };
}

/** Opens the assistant panel and hands it the request. Returns why it
 *  could not go, or null. While the assistant is off the panel shows its
 *  setup instead and drops the request (AC-2). */
export function askAssistant(
  mode: EditorAiMode,
  tabKey: string,
  text = "",
): string | null {
  const req = editorRequest(mode, tabKey, text);
  if (!req.ok) return req.error;
  useAssistantChat.getState().requestEditor(req.out);
  useStudioStore.getState().setAssistantOpen(true);
  return null;
}
