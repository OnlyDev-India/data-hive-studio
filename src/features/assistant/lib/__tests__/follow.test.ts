import { beforeEach, describe, expect, it } from "vitest";
import { useStudioStore } from "@/shared/store";
import { useAssistantChat } from "@/shared/store/assistant-chat";
import { tabKey } from "@/shared/store/tab-utils";
import type { ConnectionInfo } from "@/shared/api/types";
import { openFollowing } from "../follow";
import { markTyped, typedRecently } from "../focus-guard";

function activeKey(connId: string): string | null {
  const tab = useStudioStore.getState().workspaces[connId]?.active;
  return tab ? tabKey(tab) : null;
}

/** Opens `orders` on c1 for the agent. */
function openOrders() {
  return openFollowing("c1", () =>
    useStudioStore.getState().openTable("c1", "orders"),
  );
}

beforeEach(() => {
  markTyped(0);
  useAssistantChat.setState({ follow: true });
  useStudioStore.setState({
    open: [
      { id: "c1", name: "shop", kind: "postgres" } as ConnectionInfo,
      { id: "c2", name: "crm", kind: "postgres" } as ConnectionInfo,
    ],
    activeId: "c1",
    view: "workspace",
    workspaces: {},
    sqlSeeds: {},
  });
  // Your own tab, open before the agent does anything.
  useStudioStore.getState().openSql("c1");
});

describe("Follow and the typing guard (spec 0029 AC-11)", () => {
  it("with Follow on, the view moves to what the agent opens", () => {
    const answer = openOrders();
    expect(answer).toMatchObject({ ok: true, result: { background: false } });
    const key = activeKey("c1");
    expect(key).toContain("orders");
    expect(answer.ok && (answer.result as { tab: string }).tab).toBe(key);
  });

  it("with Follow off, it opens in the background and your tab stays", () => {
    const yours = activeKey("c1");
    useAssistantChat.setState({ follow: false });
    const answer = openOrders();
    expect(answer).toMatchObject({ ok: true, result: { background: true } });
    expect(activeKey("c1")).toBe(yours);
    const keys = useStudioStore
      .getState()
      .workspaces.c1.tabs.map((t) => tabKey(t));
    expect(keys.some((k) => k.includes("orders"))).toBe(true);
  });

  it("never moves your view while you typed in the last 2 seconds", () => {
    const yours = activeKey("c1");
    markTyped(Date.now() - 500);
    expect(typedRecently()).toBe(true);
    expect(openOrders()).toMatchObject({ result: { background: true } });
    expect(activeKey("c1")).toBe(yours);

    markTyped(Date.now() - 2500);
    expect(typedRecently()).toBe(false);
    expect(openOrders()).toMatchObject({ result: { background: false } });
  });

  it("brings the agent's connection forward only when following", () => {
    useStudioStore.setState({ activeId: "c2", view: "home" });
    useAssistantChat.setState({ follow: false });
    openOrders();
    expect(useStudioStore.getState().activeId).toBe("c2");
    expect(useStudioStore.getState().view).toBe("home");

    useAssistantChat.setState({ follow: true });
    openOrders();
    expect(useStudioStore.getState().activeId).toBe("c1");
    expect(useStudioStore.getState().view).toBe("workspace");
  });
});
