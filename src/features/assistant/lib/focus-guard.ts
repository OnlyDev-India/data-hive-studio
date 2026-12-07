// Whether an app action may move your view (spec 0029 AC-11): only with
// Follow on, and never while you are typing. A key pressed in an editor or
// an input in the last 2 seconds counts as typing.
import { useAssistantChat } from "@/shared/store/assistant-chat";

const TYPING_MS = 2000;

let lastTypedAt = 0;
let installed = false;

function isTypingTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  if (target.isContentEditable) return true;
  const tag = target.tagName;
  return tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT";
}

/** Starts watching key presses, once for the app. */
export function installTypingGuard() {
  if (installed || typeof window === "undefined") return;
  installed = true;
  window.addEventListener(
    "keydown",
    (e) => {
      if (isTypingTarget(e.target)) lastTypedAt = Date.now();
    },
    { capture: true },
  );
}

export function typedRecently(now = Date.now()): boolean {
  return now - lastTypedAt < TYPING_MS;
}

/** Test hook: pretend a key was pressed at `at`. */
export function markTyped(at = Date.now()) {
  lastTypedAt = at;
}

/** Whether the view may move to what the agent opens. */
export function mayFollow(): boolean {
  return useAssistantChat.getState().follow && !typedRecently();
}
