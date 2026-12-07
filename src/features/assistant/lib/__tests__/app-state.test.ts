import { afterEach, describe, expect, it } from "vitest";
import type { ConnectionInfo } from "@/shared/api";
import { useStudioStore, type SavedConnParams } from "@/shared/store";
import { buildAppState } from "../app-state";

const initial = useStudioStore.getState();
afterEach(() => useStudioStore.setState(initial, true));

const file = "/d/verify.db";
const sqlite = {
  id: "c1",
  name: "verify",
  kind: "sqlite",
  source_path: file,
} as unknown as ConnectionInfo;
const saved = {
  kind: "sqlite",
  source_path: file,
  host: "",
} as unknown as SavedConnParams;

describe("the app state the webview reports (spec 0030 AC-1)", () => {
  it("never carries a saved name, so it can't pick an access level", () => {
    // Rust matches each open connection to its saved entries by the target
    // it recorded at connect; the webview's link plays no part.
    useStudioStore.setState({
      open: [sqlite],
      recentParams: { c1: { ...saved, name: "verify.db" } },
      savedLocal: { "verify.db": saved },
    });
    const open = buildAppState().open[0];
    expect(open.conn_id).toBe("c1");
    expect(open).not.toHaveProperty("saved_name");
  });
});
