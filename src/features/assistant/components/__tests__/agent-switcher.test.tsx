import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type {
  AiDetectedAgent,
  AiProviderConfig,
  AiSettingsView,
} from "@/shared/api/ai";
import { useAssistantChat } from "@/shared/store/assistant-chat";
import { useStudioStore } from "@/shared/store";

const aiDetectAgents = vi.fn();
const aiSettingsGet = vi.fn();
const aiSettingsSave = vi.fn();
const aiChatStart = vi.fn();
const aiSessionEnd = vi.fn();
vi.mock("@/shared/api/ai", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/shared/api/ai")>()),
  aiDetectAgents: () => aiDetectAgents(),
  aiSettingsGet: () => aiSettingsGet(),
  aiSettingsSave: (s: unknown) => aiSettingsSave(s),
  aiChatStart: (a: unknown) => aiChatStart(a),
  aiSessionEnd: (id: string) => aiSessionEnd(id),
  aiAccessGet: () => Promise.resolve({ level: "schema" }),
}));

const { AgentSwitcher, SWITCH_BUSY_HINT, switcherEntries } =
  await import("../agent-switcher");
const { ChatPanel } = await import("../chat-panel");

const providers: AiProviderConfig[] = [
  { id: "oa", kind: "api", api: "openai", label: "OpenAI", model: "gpt" },
  { id: "cc", kind: "agent", agent: "claude", label: "Claude Code" },
  { id: "gm", kind: "api", api: "gemini", label: "Gemini", model: "g" },
  { id: "cx", kind: "agent", agent: "codex", label: "Codex" },
  { id: "lc", kind: "api", api: "openai_compat", label: "Local" },
  { id: "my", kind: "agent", agent: "custom", label: "My agent" },
];

function view(over: Partial<AiSettingsView> = {}): AiSettingsView {
  return {
    version: 1,
    enabled: true,
    setup_done: true,
    default_provider_id: "cc",
    max_tool_calls: 20,
    read_timeout_secs: 30,
    providers,
    follow_agent: true,
    has_key: { oa: true, gm: false },
    ...over,
  };
}

const detected = (
  agent: AiDetectedAgent["agent"],
  status: AiDetectedAgent["status"],
): AiDetectedAgent => ({
  agent,
  label: agent,
  path: null,
  version: null,
  status,
  note: null,
  sign_in: "",
});

beforeEach(() => {
  aiDetectAgents
    .mockReset()
    .mockResolvedValue([
      detected("claude", "found"),
      detected("codex", "not_locked"),
    ]);
  aiSettingsGet.mockReset();
  aiSettingsSave.mockReset();
  aiChatStart.mockReset().mockResolvedValue("s2");
  aiSessionEnd.mockReset().mockResolvedValue(undefined);
  useAssistantChat.setState({ status: "ready", items: [], sessionId: null });
});

// spec 0031 AC-10, AC-11
describe("switcher entries", () => {
  it("lists agents first, then API providers, each in Settings order", () => {
    expect(switcherEntries(view(), null).map((e) => e.provider.id)).toEqual([
      "cc",
      "cx",
      "my",
      "oa",
      "gm",
      "lc",
    ]);
  });

  it("gives each provider that can't start its reason", () => {
    const reasons = Object.fromEntries(
      switcherEntries(view(), [
        detected("claude", "not_found"),
        detected("codex", "not_locked"),
      ]).map((e) => [e.provider.id, e.reason]),
    );
    expect(reasons).toEqual({
      cc: "Not found",
      cx: "Not available yet",
      my: null,
      oa: null,
      gm: "No key",
      lc: "No server URL",
    });
  });

  it("shows agents ready until detection answers", () => {
    const e = switcherEntries(view(), null);
    expect(
      e.filter((x) => x.provider.kind === "agent").map((x) => x.reason),
    ).toEqual([null, null, null]);
  });

  it("an error from detection reads Not found", () => {
    const [cc] = switcherEntries(view(), [detected("claude", "error")]);
    expect(cc.reason).toBe("Not found");
  });
});

describe("the switcher dropdown", () => {
  it("checks the current one, disables the unready, and ends with Manage", async () => {
    const onManage = vi.fn();
    render(
      <AgentSwitcher
        settings={view()}
        busy={false}
        onPick={vi.fn()}
        onManage={onManage}
      />,
    );
    await userEvent.click(
      screen.getByRole("button", { name: "Provider: Claude Code" }),
    );
    // Detection runs once on the first open and fills in its reasons.
    expect(await screen.findByText("Not available yet")).toBeTruthy();
    const items = screen.getAllByRole("menuitem");
    expect(items.map((i) => i.textContent)).toEqual([
      "Claude CodeInstalled agent",
      "CodexNot available yet",
      "My agentInstalled agent",
      "OpenAIgpt",
      "GeminiNo key",
      "LocalNo server URL",
      "Manage in Settings → AI",
    ]);
    expect(items[1]).toHaveAttribute("aria-disabled", "true");
    expect(items[4]).toHaveAttribute("aria-disabled", "true");
    expect(aiDetectAgents).toHaveBeenCalledTimes(1);
    await userEvent.click(screen.getByText("Manage in Settings → AI"));
    expect(onManage).toHaveBeenCalled();
  });

  it("picking the current provider does nothing (AC-13)", async () => {
    const onPick = vi.fn();
    render(
      <AgentSwitcher
        settings={view()}
        busy={false}
        onPick={onPick}
        onManage={vi.fn()}
      />,
    );
    await userEvent.click(screen.getByRole("button"));
    await userEvent.click(await screen.findByText("Claude Code"));
    expect(onPick).not.toHaveBeenCalled();
  });

  it("is disabled with a tooltip while busy (AC-13)", () => {
    render(
      <AgentSwitcher
        settings={view()}
        busy
        onPick={vi.fn()}
        onManage={vi.fn()}
      />,
    );
    const button = screen.getByRole("button", { name: /Provider/ });
    expect(button).toBeDisabled();
    expect(button.parentElement).toHaveAttribute("title", SWITCH_BUSY_HINT);
  });
});

// spec 0031 AC-12, AC-13
describe("switching from the chat header", () => {
  beforeEach(() => {
    useStudioStore.setState({ assistantOpen: true, open: [], activeId: null });
    aiSettingsGet.mockResolvedValue(view());
    aiSettingsSave.mockImplementation((s: AiSettingsView) =>
      Promise.resolve({ ...s, has_key: view().has_key }),
    );
    useAssistantChat.setState({ status: "none", sessionId: null, error: null });
  });

  it("saves the pick as the default, then ends the chat and starts a new one", async () => {
    aiChatStart.mockResolvedValueOnce("s1");
    render(<ChatPanel />);
    await waitFor(() =>
      expect(useAssistantChat.getState().sessionId).toBe("s1"),
    );
    // The agent's ready event.
    useAssistantChat.setState({ status: "ready" });
    await userEvent.click(
      screen.getByRole("button", { name: "Provider: Claude Code" }),
    );
    await userEvent.click(await screen.findByText("OpenAI"));
    await waitFor(() => expect(aiChatStart).toHaveBeenCalledTimes(2));
    expect(aiSettingsSave).toHaveBeenCalledWith(
      expect.objectContaining({ default_provider_id: "oa" }),
    );
    expect(aiSessionEnd).toHaveBeenCalledWith("s1");
    // The save lands before the old chat ends, so the new one starts on it.
    expect(aiSettingsSave.mock.invocationCallOrder[0]).toBeLessThan(
      aiSessionEnd.mock.invocationCallOrder[0],
    );
    expect(
      screen.getByRole("button", { name: "Provider: OpenAI" }),
    ).toBeTruthy();
  });

  it("is disabled while a write card waits", async () => {
    aiChatStart.mockResolvedValueOnce("s1");
    render(<ChatPanel />);
    await waitFor(() =>
      expect(useAssistantChat.getState().sessionId).toBe("s1"),
    );
    // The agent's ready event.
    useAssistantChat.setState({ status: "ready" });
    useAssistantChat.setState({
      items: [
        {
          kind: "connect_card",
          id: "c1",
          state: "open",
          card: { name: "db", engine: "postgres", label: null, reason: "r" },
        } as never,
      ],
    });
    await waitFor(() =>
      expect(screen.getByRole("button", { name: /Provider/ })).toBeDisabled(),
    );
  });
});
