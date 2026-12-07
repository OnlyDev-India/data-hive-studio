import { existsSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { readProjectFile, ROOT } from "@/shared/theme/__tests__/css-tokens";

// Spec 0029 AC-33 and AC-37: the terminal path and the per tab assistant
// are gone, and stay gone.

const REMOVED_COMMANDS = [
  "ai_pty_input",
  "ai_pty_resize",
  "ai_pty_snapshot",
  "ai_view_set",
  "ai_agent_action",
  "ai_agent_commands",
  "ai_session_start",
  "ai_send",
  "ai_authenticate",
];

describe("removed assistant paths (spec 0029 AC-33, AC-37)", () => {
  it("ships no terminal packages", () => {
    expect(readProjectFile("package.json")).not.toContain("@xterm/");
    expect(readProjectFile("src-tauri/Cargo.toml")).not.toContain(
      "portable-pty",
    );
  });

  it("registers and calls none of the removed commands", () => {
    const lib = readProjectFile("src-tauri/src/lib.rs");
    const api = readProjectFile("src/shared/api/ai.ts");
    for (const cmd of REMOVED_COMMANDS) {
      expect(lib).not.toMatch(new RegExp(`commands::${cmd}\\b`));
      expect(api).not.toContain(`"${cmd}"`);
    }
  });

  it("keeps no terminal, hooks, log tailing or per tab panel files", () => {
    for (const path of [
      "src-tauri/src/ai/agent/pty.rs",
      "src-tauri/src/ai/agent/watch.rs",
      "src-tauri/src/ai/agent/hooks.rs",
      "src-tauri/src/ai/agent/session_log",
      "src/features/assistant/components/agent-terminal.tsx",
      "src/features/assistant/components/assistant-panel.tsx",
      "src/shared/components/assistant-slot.tsx",
    ]) {
      expect(existsSync(resolve(ROOT, path)), path).toBe(false);
    }
  });

  it("drops the terminal settings and the per connection workspace", () => {
    const settings = readProjectFile("src-tauri/src/ai/settings.rs");
    const model = readProjectFile("src-tauri/src/local_connections/model.rs");
    expect(settings).not.toMatch(/pub (agent_views|shared_workspaces):/);
    expect(model).not.toContain("ai_workspace");
  });
});
