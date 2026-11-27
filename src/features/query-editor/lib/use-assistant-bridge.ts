import { useCallback, useEffect } from "react";
import type { QueryEditorHandle } from "@/shared/components/query-editor";
import { registerEditorHandle } from "@/shared/components/query-editor/handles";
import type { EditorContext } from "@/shared/components/assistant-slot";
import { useAssistantStore } from "@/shared/store/assistant";

/** Connects one editor tab to its assistant conversation through the shared
 *  store: proposed text arrives as an inline diff, and the panel reads the
 *  editor's text and selection when you send. The app wide chat reaches the
 *  editor through its registered handle. */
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

  const getEditorContext = useCallback(
    (): EditorContext => ({
      text: editorRef.current?.getText() ?? "",
      selection: editorRef.current?.getSelectionText() ?? "",
    }),
    [editorRef],
  );
  const panelOpen = useAssistantStore((s) => !!s.panelOpen[tabKey]);
  const togglePanel = useAssistantStore((s) => s.togglePanel);
  return {
    getEditorContext,
    panelOpen,
    togglePanel: () => togglePanel(tabKey),
  };
}
