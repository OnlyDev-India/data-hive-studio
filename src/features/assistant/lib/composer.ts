// What the chat composer works with (spec 0029): the `/` actions (AC-24),
// the objects the `@` menu lists (AC-25), and Insert into editor on a code
// block (AC-19). Rust checks every connection's access again on send, so
// these only decide what to offer.
import { aiAccessGet, type AiChip, type AiOutgoing } from "@/shared/api/ai";
import { getActiveSchema, listSchemaObjects } from "@/shared/api";
import { useStudioStore } from "@/shared/store";
import { useAssistantStore } from "@/shared/store/assistant";
import { tabKey } from "@/shared/store/tab-utils";
import { editorRequest } from "@/shared/components/query-editor/assistant-requests";
import type { ConnectionInfo } from "@/shared/api/types";
import { tabDatabase } from "./app-state";
import { showTab } from "./app-actions";

export type SlashAction = "explain" | "fix" | "new";

/** DH Studio's own actions, the only ones `/` offers. */
export const SLASH_ACTIONS: {
  id: SlashAction;
  name: string;
  label: string;
  hint: string;
}[] = [
  {
    id: "explain",
    name: "explain",
    label: "Explain",
    hint: "Explain the query in the active editor tab",
  },
  {
    id: "fix",
    name: "fix",
    label: "Fix with AI",
    hint: "Fix the last failed run in the active editor tab",
  },
  { id: "new", name: "new", label: "New chat", hint: "Start a fresh chat" },
];

/** `/name rest` at the start of the draft: the action and the rest of
 *  your text, `unknown` when no action has that name. */
export function parseSlash(
  draft: string,
): { action: SlashAction | null; name: string; rest: string } | null {
  const m = /^\/(\S*)\s*([\s\S]*)$/.exec(draft.trimStart());
  if (!m) return null;
  const hit = SLASH_ACTIONS.find((a) => a.name === m[1].toLowerCase());
  return { action: hit?.id ?? null, name: m[1], rest: m[2].trim() };
}

function isMongo(kind: ConnectionInfo["kind"] | undefined): boolean {
  return kind === "mongodb" || kind === "documentdb";
}

/** The active editor tab on the active connection, if there is one. */
function activeEditorTab(): { connId: string; key: string } | null {
  const s = useStudioStore.getState();
  if (s.view !== "workspace" || !s.activeId) return null;
  const tab = s.workspaces[s.activeId]?.active;
  if (!tab || (tab.kind !== "sql" && tab.kind !== "mongo-console")) return null;
  return { connId: s.activeId, key: tabKey(tab) };
}

/** Explain or Fix on the active editor tab, or why it can't run. */
export function editorAction(
  action: "explain" | "fix",
  text: string,
): { ok: true; out: AiOutgoing } | { ok: false; error: string } {
  const tab = activeEditorTab();
  if (!tab) return { ok: false, error: "Open an editor tab first." };
  return editorRequest(action, tab.key, text);
}

/** One object the `@` menu offers. */
export interface MentionObject {
  chip: AiChip;
  /** The connection's name, the menu's group. */
  connection: string;
}

/** Whether the assistant may see `conn` at all (access not Off). */
async function visible(conn: ConnectionInfo): Promise<boolean> {
  try {
    const view = await aiAccessGet({ connId: conn.id });
    return view.level !== "off";
  } catch {
    return false;
  }
}

async function objectsOf(conn: ConnectionInfo): Promise<MentionObject[]> {
  const s = useStudioStore.getState();
  const tabDb = tabDatabase(s.workspaces[conn.id]?.active ?? null);
  if (isMongo(conn.kind)) {
    const database = tabDb ?? conn.name;
    const list = await listSchemaObjects(conn.id, "", "table", database);
    return list.map((o) => ({
      connection: conn.name,
      chip: { conn_id: conn.id, kind: "collection", database, name: o.name },
    }));
  }
  const schema = await getActiveSchema(conn.id);
  const database = tabDb ?? undefined;
  const [tables, views] = await Promise.all([
    listSchemaObjects(conn.id, schema, "table", database),
    listSchemaObjects(conn.id, schema, "view", database).catch(() => []),
  ]);
  const chip = (kind: "table" | "view", name: string): MentionObject => ({
    connection: conn.name,
    chip: {
      conn_id: conn.id,
      kind,
      ...(database ? { database } : {}),
      schema,
      name,
    },
  });
  return [
    ...tables.map((o) => chip("table", o.name)),
    ...views.map((o) => chip("view", o.name)),
  ];
}

/** The tables, views and collections of every open connection the
 *  assistant may see, grouped by connection in open order. */
export async function loadMentionObjects(): Promise<MentionObject[]> {
  const open = useStudioStore.getState().open;
  const shown = await Promise.all(open.map(visible));
  const lists = await Promise.all(
    open
      .filter((_, i) => shown[i])
      .map((c) => objectsOf(c).catch((): MentionObject[] => [])),
  );
  return lists.flat();
}

export function sameChip(a: AiChip, b: AiChip): boolean {
  return (
    a.conn_id === b.conn_id &&
    a.name === b.name &&
    (a.schema ?? null) === (b.schema ?? null) &&
    (a.database ?? null) === (b.database ?? null)
  );
}

const SQL_LANGS = new Set([
  "sql",
  "pgsql",
  "postgres",
  "postgresql",
  "mysql",
  "mariadb",
  "sqlite",
  "plsql",
]);
const MONGO_LANGS = new Set([
  "mongo",
  "mongodb",
  "mongosh",
  "js",
  "javascript",
]);

/** Whether a code block's language can go into an editor tab. */
export function insertable(lang: string): boolean {
  const l = lang.toLowerCase();
  return SQL_LANGS.has(l) || MONGO_LANGS.has(l);
}

/** Insert into editor: the active editor tab when its connection is one
 *  the assistant may see, else a new editor tab on the active connection,
 *  as the inline diff (AC-19). */
export async function insertIntoEditor(code: string): Promise<string | null> {
  const s = useStudioStore.getState();
  const target = activeEditorTab();
  const targetConn = target && s.open.find((c) => c.id === target.connId);
  if (target && targetConn && (await visible(targetConn))) {
    useAssistantStore
      .getState()
      .suggestEditorText(target.key, { text: code, note: "From the chat" });
    showTab(target.connId, target.key);
    return null;
  }
  const conn = s.open.find((c) => c.id === s.activeId);
  if (!conn) return "Open a connection first.";
  const tabDb = tabDatabase(s.workspaces[conn.id]?.active ?? null);
  if (isMongo(conn.kind)) s.openMongoConsole(conn.id, tabDb ?? conn.name, "");
  else
    s.openSql(conn.id, "", undefined, undefined, {
      database: tabDb ?? undefined,
    });
  const tab = useStudioStore.getState().workspaces[conn.id]?.active;
  if (!tab) return "The editor tab could not be opened.";
  const key = tabKey(tab);
  useAssistantStore
    .getState()
    .suggestEditorText(key, { text: code, note: "From the chat" });
  showTab(conn.id, key);
  return null;
}
