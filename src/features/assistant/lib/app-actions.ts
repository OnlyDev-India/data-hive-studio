// App actions the agent asks for (spec 0029). Rust has already resolved the
// connection and checked its access level; here they run against the same
// store actions the rest of the app uses, and the answer goes back to Rust.
// Every action that opens or focuses something follows the view only with
// Follow on and never while you are typing (AC-11); otherwise the tab opens
// in the background and the answer says so.
import { useStudioStore } from "@/shared/store";
import { useAssistantStore } from "@/shared/store/assistant";
import { editorHandle } from "@/shared/components/query-editor/handles";
import { findOwnerLeaf } from "@/shared/store/pane-layout";
import { tabKey, tabLabel } from "@/shared/store/tab-utils";
import { requestAgentRun } from "@/shared/components/query-editor/agent-runs";
import { buildAppState } from "./app-state";
import { connectSavedByName, openTool, startExport } from "./app-tools";
import { mayFollow, typedRecently } from "./focus-guard";
import {
  fail,
  isOpen,
  openFollowing,
  showConnection,
  type AppActionAnswer,
} from "./follow";

export type { AppActionAnswer };
import { readSettings, writeSetting } from "./settings-bridge";

interface OpenObjectArgs {
  conn_id: string;
  mongo: boolean;
  database: string | null;
  schema: string | null;
  name: string;
  view: "data" | "structure";
}

interface TabArgs {
  conn_id: string;
  tab: string;
}

function openObject(a: OpenObjectArgs): AppActionAnswer {
  const s = useStudioStore.getState();
  if (!isOpen(a.conn_id)) return fail("That connection is no longer open.");
  if (a.mongo) {
    const active = s.workspaces[a.conn_id]?.active;
    const database =
      a.database ??
      (active && "database" in active ? (active.database ?? null) : null);
    if (!database) return fail("Name the database this collection is in.");
    return openFollowing(a.conn_id, () =>
      s.openMongo(a.conn_id, database, a.name),
    );
  }
  if (a.view === "structure") {
    return openFollowing(a.conn_id, () =>
      s.openStructure(
        a.conn_id,
        a.name,
        a.database ?? undefined,
        a.schema ?? undefined,
      ),
    );
  }
  return openFollowing(a.conn_id, () =>
    s.openTable(
      a.conn_id,
      a.name,
      undefined,
      a.database ?? undefined,
      a.schema ?? undefined,
    ),
  );
}

/** `open_editor`: a new editor tab with the agent's text, not run. */
function openEditor(a: {
  conn_id: string;
  mongo: boolean;
  database: string | null;
  text: string;
}): AppActionAnswer {
  const s = useStudioStore.getState();
  const conn = s.open.find((c) => c.id === a.conn_id);
  if (!conn) return fail("That connection is no longer open.");
  return openFollowing(a.conn_id, () => {
    if (a.mongo) s.openMongoConsole(a.conn_id, a.database ?? conn.name, a.text);
    else
      s.openSql(a.conn_id, a.text, undefined, undefined, {
        database: a.database ?? undefined,
      });
  });
}

function hasTab(a: TabArgs): boolean {
  const ws = useStudioStore.getState().workspaces[a.conn_id];
  return !!ws?.tabs.some((t) => tabKey(t) === a.tab);
}

/** `focus_tab`: never while you are typing. */
function focusTab(a: TabArgs): AppActionAnswer {
  if (!hasTab(a)) return fail("That tab is no longer open.");
  if (typedRecently()) {
    return { ok: true, result: { tab: a.tab, background: true } };
  }
  showTab(a.conn_id, a.tab);
  return { ok: true, result: { tab: a.tab, background: false } };
}

/** `switch_connection`: never while you are typing. */
function switchConnection(a: { conn_id: string }): AppActionAnswer {
  if (!isOpen(a.conn_id)) return fail("That connection is not open.");
  if (typedRecently()) return { ok: true, result: { background: true } };
  showConnection(a.conn_id);
  return { ok: true, result: { background: false } };
}

/** `read_tab` (AC-9): the live editor when it is mounted, else the text
 *  the tab keeps for the workspace snapshot. */
function readTab(a: TabArgs): AppActionAnswer {
  if (!hasTab(a)) return fail("That tab is no longer open.");
  const editor = editorHandle(a.tab);
  const text =
    editor?.getText() ?? useStudioStore.getState().sqlSeeds[a.tab] ?? "";
  return {
    ok: true,
    result: { text, selection: editor?.getSelectionText() ?? "" },
  };
}

/** `suggest_editor_text`: the editor shows it as an inline diff. The tab
 *  comes forward when the view may follow. */
function suggestEditorText(
  a: TabArgs & { text: string; note: string },
): AppActionAnswer {
  if (!hasTab(a)) return fail("That tab is no longer open.");
  useAssistantStore
    .getState()
    .suggestEditorText(a.tab, { text: a.text, note: a.note });
  if (mayFollow()) showTab(a.conn_id, a.tab);
  return { ok: true, result: { tab: a.tab } };
}

/** The chat an action belongs to, for actions that call back into Rust. */
export interface ActionContext {
  sessionId: string;
  requestId: string;
}

/** `connId`'s agent tab: the editor tab it owns, if one is open. */
function agentTabKey(connId: string): string | null {
  const ws = useStudioStore.getState().workspaces[connId];
  const tab = ws?.tabs.find(
    (t) =>
      (t.kind === "sql" || t.kind === "mongo-console") &&
      t.agentOwner === connId,
  );
  return tab ? tabKey(tab) : null;
}

/** `run_in_tab` (AC-12, AC-13): the agent tab, created on first use or
 *  once you have typed in the old one, shows the statement and its result.
 *  Rust has refused writes and scripts already, and caps what the agent
 *  gets from the answer. */
async function runInTab(
  a: {
    conn_id: string;
    mongo: boolean;
    database: string | null;
    schema: string | null;
    statement: string;
  },
  ctx: ActionContext | undefined,
): Promise<AppActionAnswer> {
  if (!ctx) return fail("No chat is running.");
  const s = useStudioStore.getState();
  const conn = s.open.find((c) => c.id === a.conn_id);
  if (!conn) return fail("That connection is no longer open.");
  let key = agentTabKey(a.conn_id);
  let background = false;
  if (key) {
    if (mayFollow()) showTab(a.conn_id, key);
    else background = true;
  } else {
    const opened = openFollowing(a.conn_id, () => {
      if (a.mongo)
        s.openMongoConsole(a.conn_id, a.database ?? conn.name, a.statement);
      else
        s.openSql(a.conn_id, a.statement, undefined, undefined, {
          database: a.database ?? undefined,
          schema: a.schema ?? undefined,
        });
    });
    if (!opened.ok) return opened;
    const r = opened.result as { tab: string | null; background: boolean };
    if (!r.tab) return fail("Could not open the agent tab.");
    key = r.tab;
    background = r.background;
    useStudioStore.getState().setAgentOwner(a.conn_id, key, a.conn_id);
  }
  const tab = useStudioStore
    .getState()
    .workspaces[a.conn_id]?.tabs.find((t) => tabKey(t) === key);
  const outcome = await requestAgentRun(key, {
    sessionId: ctx.sessionId,
    requestId: ctx.requestId,
    statement: a.statement,
    database: a.database,
    schema: a.schema,
  });
  return {
    ok: true,
    result: {
      tab: key,
      title: tab ? tabLabel(tab) : "the agent tab",
      background,
      ...outcome,
    },
  };
}

function setSetting(a: { key: string; value: unknown }): AppActionAnswer {
  const error = writeSetting(a.key, a.value);
  return error ? fail(error) : { ok: true, result: null };
}

export async function runAppAction(
  action: string,
  args: Record<string, unknown>,
  ctx?: ActionContext,
): Promise<AppActionAnswer> {
  const a = args as never;
  try {
    switch (action) {
      case "app_state":
        return { ok: true, result: buildAppState() };
      case "open_object":
        return openObject(a);
      case "open_editor":
        return openEditor(a);
      case "focus_tab":
        return focusTab(a);
      case "switch_connection":
        return switchConnection(a);
      case "read_tab":
        return readTab(a);
      case "suggest_editor_text":
        return suggestEditorText(a);
      case "run_in_tab":
        return await runInTab(a, ctx);
      case "open_tool":
        return await openTool(a);
      case "start_export":
        return await startExport(a);
      case "get_settings":
        return { ok: true, result: readSettings() };
      case "set_setting":
        return setSetting(a);
      case "connect":
        return await connectSavedByName(a);
      default:
        return fail(`DH Studio can't do ${action} yet.`);
    }
  } catch (e) {
    return fail(e instanceof Error ? e.message : String(e));
  }
}

/** A step's Show link: focuses the tab the agent opened. */
export function showTab(connId: string, key: string): boolean {
  const s = useStudioStore.getState();
  const ws = s.workspaces[connId];
  const tab = ws?.tabs.find((t) => tabKey(t) === key);
  if (!ws || !tab) return false;
  const owner = findOwnerLeaf(ws.layout, key);
  showConnection(connId);
  if (owner) useStudioStore.getState().selectTab(connId, owner.id, tab);
  return true;
}
