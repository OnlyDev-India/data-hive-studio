import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { AI_ACCESS_CHANGED } from "@/shared/api/ai";
import { useStudioStore } from "@/shared/store";

const aiAccessGet = vi.fn();
vi.mock("@/shared/api/ai", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/shared/api/ai")>()),
  aiAccessGet: (args: { connId: string }) => aiAccessGet(args),
}));

const { OffNote } = await import("../off-note");

const conn = (id: string, name: string) =>
  ({ id, name, kind: "postgres" }) as never;

let levels: Record<string, string> = {};

beforeEach(() => {
  levels = { a: "off", b: "schema" };
  aiAccessGet
    .mockReset()
    .mockImplementation(({ connId }: { connId: string }) =>
      Promise.resolve({ level: levels[connId] }),
    );
  useStudioStore.setState({
    open: [conn("a", "Orders prod"), conn("b", "Billing")],
    activeId: "a",
    settingsOpen: false,
    settingsSection: null,
  });
});

// spec 0031 AC-9
describe("the Off note above the composer", () => {
  it("names an Off connection and links to Settings → AI", async () => {
    render(<OffNote />);
    expect(
      await screen.findByText(/The assistant can't see Orders prod\./),
    ).toBeTruthy();
    await userEvent.click(screen.getByText("Change it in Settings → AI."));
    expect(useStudioStore.getState().settingsOpen).toBe(true);
    expect(useStudioStore.getState().settingsSection).toBe("ai");
  });

  it("goes when you switch to a connection that isn't Off", async () => {
    render(<OffNote />);
    await screen.findByText(/can't see Orders prod/);
    act(() => useStudioStore.setState({ activeId: "b" }));
    await vi.waitFor(() => expect(screen.queryByText(/can't see/)).toBeNull());
  });

  it("goes when the level changes", async () => {
    render(<OffNote />);
    await screen.findByText(/can't see Orders prod/);
    levels.a = "schema";
    act(() => {
      window.dispatchEvent(new Event(AI_ACCESS_CHANGED));
    });
    await vi.waitFor(() => expect(screen.queryByText(/can't see/)).toBeNull());
  });

  it("shows nothing when the connection isn't Off", async () => {
    useStudioStore.setState({ activeId: "b" });
    render(<OffNote />);
    await vi.waitFor(() => expect(aiAccessGet).toHaveBeenCalled());
    expect(screen.queryByText(/can't see/)).toBeNull();
  });
});
