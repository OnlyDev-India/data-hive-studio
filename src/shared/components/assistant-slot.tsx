import { Suspense, type ComponentType } from "react";
import { EdgePanelSlot } from "@/shared/components/edge-panel-slot";
import { isTauri } from "@/shared/lib/runtime";
import { useAssistantStore } from "@/shared/store/assistant";

// The AI assistant's side panel slot (spec 0026). The query editor renders
// this slot; the shell fills it with the assistant feature's panel through
// `registerAssistantPanel`, so `features/query-editor` never imports
// `features/assistant` (one way deps: shell → features → shared). Nothing
// registers on the web build, so the slot stays empty there (AC-22).

export interface EditorContext {
  text: string;
  selection: string;
}

export interface AssistantPanelProps {
  tabKey: string;
  connId: string;
  /** `undefined` = the connection's own database. */
  database?: string;
  schema?: string;
  /** Read from the editor at send time. */
  getEditorContext: () => EditorContext;
  onClose: () => void;
}

let Panel: ComponentType<AssistantPanelProps> | null = null;

export function registerAssistantPanel(
  panel: ComponentType<AssistantPanelProps>,
) {
  Panel = panel;
}

/** True when this build shows the assistant (desktop, panel registered). */
export function assistantAvailable(): boolean {
  return isTauri() && Panel !== null;
}

const PANEL_WIDTH = 380;

export function AssistantSlot(props: Omit<AssistantPanelProps, "onClose">) {
  const { tabKey } = props;
  const open = useAssistantStore((s) => !!s.panelOpen[tabKey]);
  // Mount the panel only once it was first opened on this tab.
  const opened = useAssistantStore((s) => tabKey in s.panelOpen);
  const setPanelOpen = useAssistantStore((s) => s.setPanelOpen);
  const P = Panel;
  if (!P || !isTauri() || !opened) return null;
  return (
    <EdgePanelSlot side="right" open={open} width={PANEL_WIDTH}>
      <div className="flex h-full shrink-0 flex-col" style={{ width: PANEL_WIDTH }}>
        <Suspense fallback={null}>
          <P {...props} onClose={() => setPanelOpen(tabKey, false)} />
        </Suspense>
      </div>
    </EdgePanelSlot>
  );
}
