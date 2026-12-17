import { beforeEach, describe, expect, it, vi } from "vitest";

const { deleteLocalConnection } = vi.hoisted(() => ({
  deleteLocalConnection: vi.fn().mockResolvedValue(undefined),
}));
vi.mock("../../api/connection", () => ({ closeConnection: vi.fn() }));
vi.mock("@/shared/api/local-connections", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/shared/api/local-connections")>()),
  deleteLocalConnection,
}));
vi.mock("@/shared/api/web", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/shared/api/web")>()),
  WEB: false,
}));

import { migratePins, useStudioStore } from "../store";
import { DEFAULT_WORKSPACE } from "../workspace";
import type { StudioTab } from "../tab-utils";
import type { SavedConnParams, SavedWorkspace } from "../types";
import { buildWorkspaceSnapshot } from "../workspace-persistence";
import type { ConnectionInfo, TableRef } from "../../api/types";

const users: StudioTab = { kind: "table", name: "users", tabId: 1 };

/** A saved workspace with one table tab and a diagram layout. */
function savedWith(tag: string): SavedWorkspace {
  return {
    workspace: { ...DEFAULT_WORKSPACE, tabs: [users], active: users },
    sqlSeeds: {},
    relationLayouts: { [tag]: { positions: {} } } as never,
  };
}

const conn = (
  id: string,
  conn_key: string | null,
  claim_keys?: string[],
): ConnectionInfo => ({
  id,
  name: "orders",
  kind: "postgres",
  conn_key,
  ...(claim_keys ? { claim_keys } : {}),
});

const entry = (id: string): SavedConnParams => ({
  id,
  kind: "postgres",
  host: "db",
  port: 5432,
  user: "u",
  password: "",
  database: "orders",
});

beforeEach(() => {
  localStorage.clear();
  deleteLocalConnection.mockClear();
  useStudioStore.setState({
    open: [],
    recent: [],
    activeId: null,
    workspaces: {},
    sqlSeeds: {},
    seedFilePaths: {},
    recentParams: {},
    pendingWorkspaceRestore: {},
    pausedTabs: {},
    relationLayouts: {},
    compareTabs: {},
    savedLocal: {},
    savedLocalLoaded: false,
    pins: [],
  } as never);
});

const pending = () => useStudioStore.getState().pendingWorkspaceRestore;

describe("claims (spec 0032 AC-6, AC-8)", () => {
  it("takes its own key first, then the first claim key that has an entry", () => {
    useStudioStore.setState({
      pendingWorkspaceRestore: {
        "postgres:u@db:5432/orders": savedWith("target"),
        "postgres:orders": savedWith("legacy"),
      },
    });
    useStudioStore
      .getState()
      .openConn(
        conn("c1", "saved:A", ["postgres:u@db:5432/orders", "postgres:orders"]),
      );
    const s = useStudioStore.getState();
    expect(Object.keys(s.relationLayouts.c1 ?? {})).toEqual(["target"]);
    expect(Object.keys(pending())).toEqual(["postgres:orders"]);
  });

  it("gives an old shared entry to the first of two servers, once", () => {
    useStudioStore.setState({
      pendingWorkspaceRestore: { "postgres:orders": savedWith("legacy") },
    });
    const s = useStudioStore.getState();
    s.openConn(conn("a", "postgres:u@a:5432/orders", ["postgres:orders"]));
    s.openConn(conn("b", "postgres:u@b:5432/orders", ["postgres:orders"]));
    const now = useStudioStore.getState();
    expect(now.workspaces.a?.tabs).toHaveLength(1);
    expect(now.workspaces.b?.tabs ?? []).toHaveLength(0);
    expect(pending()).toEqual({});
  });

  it("lets a saved entry's first open take over its unsaved target state", () => {
    useStudioStore.setState({
      pendingWorkspaceRestore: { "sqlite:/a.db": savedWith("file") },
    });
    useStudioStore.getState().openConn(conn("c1", "saved:F", ["sqlite:/a.db"]));
    expect(useStudioStore.getState().workspaces.c1?.tabs).toHaveLength(1);
    expect(pending()).toEqual({});
  });

  it("ignores pending state when it has its own entry already", () => {
    useStudioStore.setState({
      pendingWorkspaceRestore: {
        "saved:A": savedWith("own"),
        "postgres:orders": savedWith("legacy"),
      },
    });
    useStudioStore
      .getState()
      .openConn(conn("c1", "saved:A", ["postgres:orders"]));
    expect(Object.keys(useStudioStore.getState().relationLayouts.c1)).toEqual([
      "own",
    ]);
    expect(Object.keys(pending())).toEqual(["postgres:orders"]);
  });

  it("rewrites a claimed compare tab's sides to the new key", () => {
    const ref: TableRef = {
      conn_id: "old",
      conn_key: "postgres:orders",
      table: "t",
    };
    const elsewhere: TableRef = {
      conn_id: "x",
      conn_key: "mysql:other",
      table: "t",
    };
    const w = savedWith("x");
    w.compareSetups = {
      "compare:old:1": {
        left: ref,
        right: elsewhere,
        key_columns: null,
        excluded_columns: [],
        filter: "",
      },
    };
    useStudioStore.setState({
      pendingWorkspaceRestore: { "postgres:orders": w },
    });
    useStudioStore
      .getState()
      .openConn(
        conn("c1", "saved:A", ["postgres:u@db:5432/orders", "postgres:orders"]),
      );
    const setup = useStudioStore.getState().compareTabs["compare:old:1"];
    expect(setup.left?.conn_key).toBe("saved:A");
    expect(setup.right?.conn_key).toBe("mysql:other");
  });

  it("files and claims nothing without a key", () => {
    useStudioStore.setState({
      pendingWorkspaceRestore: { "sqlite:fresh": savedWith("x") },
    });
    useStudioStore.getState().openConn(conn("c1", null, ["sqlite:fresh"]));
    useStudioStore.setState((s) => ({
      workspaces: {
        ...s.workspaces,
        c1: { ...DEFAULT_WORKSPACE, tabs: [users] },
      },
    }));
    useStudioStore.getState().closeConn("c1");
    expect(Object.keys(pending())).toEqual(["sqlite:fresh"]);
  });
});

describe("filing by key (spec 0032 AC-3, AC-4)", () => {
  it("brings tabs back after a rename, by the saved id", () => {
    const s = useStudioStore.getState();
    useStudioStore.setState({
      savedLocal: { Orders: entry("A") },
      savedLocalLoaded: true,
    });
    s.openConn(conn("c1", "saved:A"));
    useStudioStore.setState((st) => ({
      workspaces: {
        ...st.workspaces,
        c1: { ...st.workspaces.c1, tabs: [users] },
      },
    }));
    s.closeConn("c1");
    // Renamed: same id under a new name.
    useStudioStore.setState({ savedLocal: { "Orders prod": entry("A") } });
    s.openConn(conn("c2", "saved:A"));
    expect(useStudioStore.getState().workspaces.c2?.tabs).toEqual([users]);
  });

  it("keeps two servers with a same named database apart", () => {
    const s = useStudioStore.getState();
    s.openConn(conn("a", "postgres:u@a:5432/orders"));
    s.openConn(conn("b", "postgres:u@b:5432/orders"));
    useStudioStore.setState((st) => ({
      workspaces: {
        ...st.workspaces,
        a: { ...st.workspaces.a, tabs: [users] },
      },
    }));
    const snap = buildWorkspaceSnapshot(useStudioStore.getState());
    expect(Object.keys(snap.byConn)).toEqual(["postgres:u@a:5432/orders"]);
  });

  it("stops filing a session whose saved entry was deleted", () => {
    useStudioStore.setState({ savedLocal: {}, savedLocalLoaded: true });
    useStudioStore.getState().openConn(conn("c1", "saved:gone"));
    useStudioStore.setState((st) => ({
      workspaces: {
        ...st.workspaces,
        c1: { ...st.workspaces.c1, tabs: [users] },
      },
    }));
    expect(buildWorkspaceSnapshot(useStudioStore.getState()).byConn).toEqual(
      {},
    );
    useStudioStore.getState().closeConn("c1");
    expect(pending()).toEqual({});
  });

  it("keeps filing a saved key before saved entries have loaded", () => {
    useStudioStore.getState().openConn(conn("c1", "saved:A"));
    useStudioStore.setState((st) => ({
      workspaces: {
        ...st.workspaces,
        c1: { ...st.workspaces.c1, tabs: [users] },
      },
    }));
    expect(
      Object.keys(buildWorkspaceSnapshot(useStudioStore.getState()).byConn),
    ).toEqual(["saved:A"]);
  });
});

describe("pins (spec 0032 AC-8)", () => {
  it("moves name pins to id pins and leaves the rest", () => {
    const saved = { Orders: entry("A"), Logs: entry("B") };
    expect(
      migratePins(["local:Orders", "srv:p:c", "local:Gone", "local:B"], saved),
    ).toEqual(["local:A", "srv:p:c", "local:Gone", "local:B"]);
  });

  it("returns the same list when nothing changes", () => {
    const pins = ["srv:p:c"];
    expect(migratePins(pins, { Orders: entry("A") })).toBe(pins);
  });

  it("keeps the pin through a rename", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    vi.mocked(invoke).mockResolvedValueOnce({ id: "A", name: "Renamed" });
    useStudioStore.setState({
      savedLocal: { Orders: { ...entry("A"), name: "Orders" } },
      pins: ["local:A"],
    });
    await useStudioStore
      .getState()
      .updateSavedLocal("Orders", "Renamed", { ...entry("A"), name: "Orders" });
    const s = useStudioStore.getState();
    expect(s.pins).toEqual(["local:A"]);
    expect(s.savedLocal.Renamed?.id).toBe("A");
  });
});

vi.mock("@tauri-apps/api/core", async () =>
  (await import("@/test/mock-tauri")).mockTauriCore(),
);

describe("delete (spec 0032 AC-12)", () => {
  it("drops what the entry filed and its pin, and keeps other entries' state", async () => {
    localStorage.setItem(
      "dh-studio:grid-layout:v2:saved:A::orders::public::t",
      "{}",
    );
    localStorage.setItem(
      "dh-studio:grid-layout:v2:saved:AB::orders::public::t",
      "{}",
    );
    useStudioStore.setState({
      savedLocal: { Orders: entry("A"), Other: entry("AB") },
      pins: ["local:A", "local:AB"],
      pendingWorkspaceRestore: {
        "saved:A": savedWith("a"),
        "saved:AB": savedWith("ab"),
      },
    });
    useStudioStore.getState().openConn(conn("live", "saved:A"));
    useStudioStore.setState((st) => ({
      relationLayouts: { ...st.relationLayouts, live: { x: {} } as never },
    }));
    await useStudioStore.getState().deleteSavedLocal("Orders");
    const s = useStudioStore.getState();
    expect(deleteLocalConnection).toHaveBeenCalledWith("Orders");
    expect(s.pins).toEqual(["local:AB"]);
    expect(Object.keys(s.pendingWorkspaceRestore)).toEqual(["saved:AB"]);
    expect(s.relationLayouts.live).toBeUndefined();
    // The open session keeps working.
    expect(s.open.map((c) => c.id)).toEqual(["live"]);
    expect(
      localStorage.getItem(
        "dh-studio:grid-layout:v2:saved:A::orders::public::t",
      ),
    ).toBeNull();
    expect(
      localStorage.getItem(
        "dh-studio:grid-layout:v2:saved:AB::orders::public::t",
      ),
    ).toBe("{}");
  });
});
