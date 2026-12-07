import { useEffect, useState } from "react";
import { EyeOff } from "lucide-react";
import { AI_ACCESS_CHANGED, aiAccessGet } from "@/shared/api/ai";
import { useStudioStore } from "@/shared/store";

/** A quiet line above the composer when the active connection is Off (spec
 *  0031 AC-9). Drawn by the webview only: it is not part of the app state
 *  the agent gets. Rust still refuses every tool call on that connection,
 *  this only tells you why. */
export function OffNote() {
  const activeId = useStudioStore((s) => s.activeId);
  const name = useStudioStore(
    (s) => s.open.find((c) => c.id === s.activeId)?.name ?? null,
  );
  const openSettings = useStudioStore((s) => s.setSettingsOpen);
  // The connection the answer is for, so a stale answer never shows.
  const [off, setOff] = useState<string | null>(null);

  useEffect(() => {
    if (!activeId) return;
    let live = true;
    const load = () =>
      void aiAccessGet({ connId: activeId })
        .then((v) => live && setOff(v.level === "off" ? activeId : null))
        .catch(() => live && setOff(null));
    load();
    window.addEventListener(AI_ACCESS_CHANGED, load);
    return () => {
      live = false;
      window.removeEventListener(AI_ACCESS_CHANGED, load);
    };
  }, [activeId]);

  if (!activeId || off !== activeId) return null;
  return (
    <p className="text-caption text-muted-foreground flex items-center gap-1.5 border-t px-3 py-1.5">
      <EyeOff className="size-3 shrink-0" aria-hidden />
      <span>
        The assistant can't see {name ?? "this connection"}.{" "}
        <button
          type="button"
          className="text-foreground underline underline-offset-2"
          onClick={() => openSettings(true, "ai")}
        >
          Change it in Settings → AI.
        </button>
      </span>
    </p>
  );
}
