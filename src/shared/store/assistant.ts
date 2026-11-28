import { create } from "zustand";
import type { AiStepStatus, AiWriteStatus } from "@/shared/api";

// What the app wide assistant (spec 0029) hands to an editor tab, and the
// step shapes its database steps draw. The query editor never imports the
// assistant feature; it picks proposed text up through here.

/** A `propose_write` card (AC-11). `running` once you pressed Run and the
 *  gate passed, until Rust says how it went. */
export interface AssistantWrite {
  reason: string;
  state: "pending" | "running" | AiWriteStatus;
  rows_affected?: number;
  error?: string;
}

export interface AssistantStep {
  call_id: string;
  tool: string;
  statement: string;
  status: "running" | AiStepStatus;
  elapsed_ms?: number;
  preview?: unknown;
  /** Set on a write card, which shows in the steps where it was asked. */
  write?: AssistantWrite;
}

export interface EditorSuggestion {
  text: string;
  note: string;
}

interface AssistantStore {
  /** Proposed editor text waiting for its tab's editor to pick it up. */
  editorSuggestion: Record<string, EditorSuggestion>;
  /** Hands proposed text to `tabKey`'s editor. */
  suggestEditorText: (tabKey: string, s: EditorSuggestion) => void;
  takeEditorSuggestion: (tabKey: string) => EditorSuggestion | null;
}

export const useAssistantStore = create<AssistantStore>()((set, get) => ({
  editorSuggestion: {},
  suggestEditorText: (tabKey, suggestion) =>
    set((s) => ({
      editorSuggestion: { ...s.editorSuggestion, [tabKey]: suggestion },
    })),
  takeEditorSuggestion: (tabKey) => {
    const s = get().editorSuggestion[tabKey] ?? null;
    if (s)
      set((st) => {
        const next = { ...st.editorSuggestion };
        delete next[tabKey];
        return { editorSuggestion: next };
      });
    return s;
  },
}));
