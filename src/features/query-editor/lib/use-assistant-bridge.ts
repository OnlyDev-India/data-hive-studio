import { useEffect } from "react";
import type { QueryEditorHandle } from "@/shared/components/query-editor";
import { registerEditorHandle } from "@/shared/components/query-editor/handles";
import { useAssistantStore } from "@/shared/store/assistant";

/** Connects one editor tab to the app wide assistant (spec 0029): proposed
 *  text arrives through the shared store as an inline diff, and the chat
 *  reads the editor through its registered handle. */
export function useAssistantBridge(
  tabKey: string,
  editorRef: React.RefObject<QueryEditorHandle | null>,
) {
  useEffect(() => registerEditorHandle(tabKey, editorRef), [tabKey, editorRef]);
  const pending = useAssistantStore((s) => s.editorSuggestion[tabKey]);
  useEffect(() => {
    if (!pending) return;
    const editor = editorRef.current;
    if (!editor) return;
    const s = useAssistantStore.getState().takeEditorSuggestion(tabKey);
    if (s) editor.proposeText(s.text, s.note);
  }, [pending, tabKey, editorRef]);
}
