// The heavier app actions (spec 0029 AC-14, AC-15, AC-17): tools on a
// connection, an export through your save dialog, and the connect behind a
// connect card you answered. Rust already checked the connection, the
// engine and the format.
import { createRowAccumulator, executeOpStream } from "@/shared/api";
import { getActiveSchema } from "@/shared/api/connection";
import { WEB } from "@/shared/api/web";
import {
  EMPTY_COMPARE_SETUP,
  stableConnKey,
  useStudioStore,
} from "@/shared/store";
import { openQueryBuilderFor } from "@/shared/store/query-builder";
import { tabKey } from "@/shared/store/tab-utils";
import type { TableRef } from "@/shared/api/types";
import { saveExport, type ExportFormat } from "@/features/data-export";
import { connectSaved, needsPassword } from "@/features/connections";
import { fail, openFollowing, type AppActionAnswer } from "./follow";
import { mayFollow } from "./focus-guard";

interface ToolArgs {
  conn_id: string;
  tool:
    | "er_diagram"
    | "compare"
    | "monitor"
    | "query_builder"
    | "aggregation"
    | "activity";
  database: string | null;
  schema: string | null;
  objects: string[];
}

export async function openTool(a: ToolArgs): Promise<AppActionAnswer> {
  const s = useStudioStore.getState();
  const conn = s.open.find((c) => c.id === a.conn_id);
  if (!conn) return fail("That connection is no longer open.");
  const pg = conn.kind === "postgres";
  const mysql = conn.kind === "mysql" || conn.kind === "mariadb";
  const mongo = conn.kind === "mongodb" || conn.kind === "documentdb";
  const database = a.database ?? undefined;
  // Postgres works in a schema, MySQL in a database: default to the
  // server's current one, as the app's own menus do.
  const schema =
    a.schema ?? (pg ? await getActiveSchema(a.conn_id) : undefined);
  const first = a.objects[0];
  switch (a.tool) {
    case "er_diagram": {
      const db =
        database ?? (mysql ? await getActiveSchema(a.conn_id) : undefined);
      return openFollowing(a.conn_id, () =>
        s.openRelationDiagram(a.conn_id, {
          database: db,
          schema: pg ? schema : undefined,
          focusTable: first,
        }),
      );
    }
    case "compare": {
      const ref = (table: string | undefined): TableRef | null =>
        table
          ? {
              conn_id: a.conn_id,
              conn_key: stableConnKey(conn) ?? "",
              database: pg || mongo ? database : undefined,
              schema: pg ? schema : undefined,
              table,
            }
          : null;
      const left = ref(first);
      const right = ref(a.objects[1]);
      return openFollowing(a.conn_id, () => {
        s.openCompare(a.conn_id, left ?? undefined);
        const tab = useStudioStore.getState().workspaces[a.conn_id]?.active;
        if (!tab || tab.kind !== "compare" || !right) return;
        const key = tabKey(tab);
        const setup =
          useStudioStore.getState().compareTabs[key] ?? EMPTY_COMPARE_SETUP;
        useStudioStore
          .getState()
          .setCompareSetup(key, { ...setup, left: setup.left ?? left, right });
      });
    }
    case "monitor":
      return openFollowing(a.conn_id, () => s.openMonitor(a.conn_id));
    case "activity":
      return openFollowing(a.conn_id, () => s.openActivityTab(a.conn_id));
    case "query_builder":
      return openFollowing(a.conn_id, () =>
        openQueryBuilderFor(conn, { database, schema, table: first }),
      );
    case "aggregation":
      if (!first) return fail("Name the collection.");
      return openFollowing(a.conn_id, () =>
        s.openAggregation(a.conn_id, database ?? conn.name, first),
      );
  }
}

/** `start_export` (AC-15): the whole object, read fresh, then your save
 *  dialog. Nothing is written unless you save; only the file name goes back
 *  to the agent. */
export async function startExport(a: {
  conn_id: string;
  database: string | null;
  schema: string | null;
  object: string;
  format: ExportFormat;
}): Promise<AppActionAnswer> {
  if (!useStudioStore.getState().open.some((c) => c.id === a.conn_id)) {
    return fail("That connection is no longer open.");
  }
  const acc = createRowAccumulator();
  const meta = await executeOpStream(
    a.conn_id,
    { kind: "select", table: a.object },
    acc.push,
    a.database ?? undefined,
    a.schema ?? undefined,
  );
  const streamed = acc.finish();
  const columns = streamed.columns.length > 0 ? streamed.columns : meta.columns;
  const path = await saveExport(
    { table: a.object, columns, rows: streamed.rows },
    a.format,
  );
  if (!path) return { ok: true, result: { status: "cancelled" } };
  const file = path.split(/[\\/]/).pop() ?? path;
  return { ok: true, result: { status: "saved", file } };
}

/** Connect on a connect card you answered (AC-17): the normal connect,
 *  SSH tunnel and stored secrets included. */
export async function connectSavedByName(a: {
  saved_name: string;
}): Promise<AppActionAnswer> {
  const s = useStudioStore.getState();
  const p = s.savedLocal[a.saved_name];
  if (!p) return fail("That saved connection is gone.");
  if (needsPassword(p, WEB)) {
    return fail(
      "This connection needs its password. The user can connect from the home screen.",
    );
  }
  const backTo = s.activeId;
  const view = s.view;
  const conn = await connectSaved(p.kind || "postgres", {
    ...p,
    name: a.saved_name,
  });
  if (!mayFollow()) {
    const now = useStudioStore.getState();
    if (backTo !== null) now.setActive(backTo);
    now.setView(view);
  }
  return { ok: true, result: { conn_id: conn.id } };
}
