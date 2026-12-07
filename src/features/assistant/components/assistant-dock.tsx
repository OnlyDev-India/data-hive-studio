import { useEffect, useRef, useState } from "react";
import { EdgePanelSlot } from "@/shared/components/edge-panel-slot";
import { useStudioStore } from "@/shared/store";
import { ChatPanel } from "./chat-panel";
import { useSettingsBridge } from "../lib/settings-bridge";

/** The docked right column that holds the app wide assistant (spec 0029
 *  AC-1): beside the whole workspace, pushing it over, resizable from its
 *  left edge. It stays mounted while closed, so the chat keeps running. */
export function AssistantDock() {
  const open = useStudioStore((s) => s.assistantOpen);
  const width = useStudioStore((s) => s.assistantWidth);
  const setWidth = useStudioStore((s) => s.setAssistantWidth);
  const [dragging, setDragging] = useState(false);
  useSettingsBridge();
  const drag = useRef<{ x: number; w: number } | null>(null);

  useEffect(() => {
    if (!dragging) return;
    const move = (e: PointerEvent) => {
      const d = drag.current;
      if (d) setWidth(d.w - (e.clientX - d.x));
    };
    const up = () => {
      drag.current = null;
      setDragging(false);
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    return () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
    };
  }, [dragging, setWidth]);

  return (
    <EdgePanelSlot
      open={open}
      width={width}
      side="right"
      transition={dragging ? { duration: 0 } : undefined}
    >
      <div
        role="separator"
        aria-orientation="vertical"
        aria-label="Resize the assistant"
        className="hover:bg-primary/30 absolute inset-y-0 left-0 z-10 w-1 cursor-col-resize"
        onPointerDown={(e) => {
          e.preventDefault();
          drag.current = { x: e.clientX, w: width };
          setDragging(true);
        }}
      />
      <div className="flex h-full shrink-0" style={{ width }}>
        <ChatPanel />
      </div>
    </EdgePanelSlot>
  );
}
