import {
  connectMongo,
  connectMysql,
  connectPostgres,
  openDatabasePath,
  type ConnGuard,
  type ConnectionInfo,
  type SavedDbKind,
} from "@/shared/api";
import { useStudioStore, type SavedConnParams } from "@/shared/store";
import {
  mongoConnectParams,
  mongoKindOf,
  mysqlConnectParams,
  mysqlKindOf,
  pgConnectParams,
} from "./build-params";
import type {
  MongoFormValues,
  MySqlFormValues,
  PgFormValues,
} from "./form-values";
import {
  mongoFormFromSaved,
  mysqlFormFromSaved,
  pgFormFromSaved,
} from "./from-saved";
import { guardFromForm, guardToForm, isPlainGuard } from "./guard-form";

/** Runs after a successful connect, before the workspace opens. */
type BeforeOpen = () => Promise<void>;

/* `savedId` on the connects below: the `id` of the saved entry being opened,
 * passed only by `connectSaved`. Rust keeps it only when that entry's target
 * is the one opened (spec 0032 AC-7); the form and Recent list pass none and
 * Rust finds the entry by target. */

export async function connectPg(
  pg: PgFormValues,
  beforeOpen?: BeforeOpen,
  savedId?: string,
): Promise<ConnectionInfo> {
  const st = useStudioStore.getState();
  st.setPgConnecting(true);
  try {
    const params = pgConnectParams(pg);
    const name = pg.name.trim() || undefined;
    const conn = await connectPostgres(params, savedId);
    st.pushRecentParams(conn.id, { ...params, kind: "postgres", name });
    await beforeOpen?.();
    st.openConn(conn);
    return conn;
  } finally {
    useStudioStore.getState().setPgConnecting(false);
  }
}

export async function connectMysqlForm(
  my: MySqlFormValues,
  kind: SavedDbKind,
  beforeOpen?: BeforeOpen,
  savedId?: string,
): Promise<ConnectionInfo> {
  const st = useStudioStore.getState();
  st.setMysqlConnecting(true);
  try {
    const params = mysqlConnectParams(my);
    const name = my.name.trim() || undefined;
    const conn = await connectMysql(params, mysqlKindOf(kind), savedId);
    st.pushRecentParams(conn.id, {
      ...params,
      database: params.database ?? "",
      kind: mysqlKindOf(kind),
      name,
    });
    await beforeOpen?.();
    st.openConn(conn);
    return conn;
  } finally {
    useStudioStore.getState().setMysqlConnecting(false);
  }
}

export async function connectMongoForm(
  mongo: MongoFormValues,
  kind: SavedDbKind,
  beforeOpen?: BeforeOpen,
  savedId?: string,
): Promise<ConnectionInfo> {
  const st = useStudioStore.getState();
  st.setMongoConnecting(true);
  try {
    const params = mongoConnectParams(mongo);
    const name = mongo.name.trim() || undefined;
    const conn = await connectMongo(params, savedId);
    st.pushRecentParams(conn.id, { ...params, kind: mongoKindOf(kind), name });
    await beforeOpen?.();
    st.openConn(conn);
    return conn;
  } finally {
    useStudioStore.getState().setMongoConnecting(false);
  }
}

export async function openSqliteFile(
  path: string,
  guard: ConnGuard,
  beforeOpen?: BeforeOpen,
  savedId?: string,
): Promise<ConnectionInfo> {
  const plain = isPlainGuard(guard) ? undefined : guard;
  const conn = savedId
    ? await openDatabasePath(path, plain, savedId)
    : plain
      ? await openDatabasePath(path, plain)
      : await openDatabasePath(path);
  await beforeOpen?.();
  useStudioStore.getState().openConn(conn);
  return conn;
}

/** Connect a saved or recent entry without the form. Throws the backend error. */
export async function connectSaved(
  kind: SavedDbKind,
  params: SavedConnParams,
  password?: string,
  beforeOpen?: BeforeOpen,
): Promise<ConnectionInfo> {
  const p = password === undefined ? params : { ...params, password };
  if (kind === "sqlite") {
    if (!p.source_path) throw new Error("This connection has no file path.");
    const guard = guardFromForm(guardToForm(p));
    return openSqliteFile(p.source_path, guard, beforeOpen, p.id);
  }
  if (kind === "postgres")
    return connectPg(pgFormFromSaved(p), beforeOpen, p.id);
  if (kind === "mysql" || kind === "mariadb")
    return connectMysqlForm(mysqlFormFromSaved(p), kind, beforeOpen, p.id);
  return connectMongoForm(mongoFormFromSaved(p), kind, beforeOpen, p.id);
}

/** Ask when the password wasn't remembered or isn't saved. */
export function needsPassword(
  params: {
    kind?: SavedDbKind;
    password?: string;
    remember_secret?: boolean;
    secret_missing?: boolean;
  },
  web: boolean,
) {
  if (params.kind === "sqlite") return false;
  if (web) return !params.password;
  return params.remember_secret === false || params.secret_missing === true;
}

export function uniqueCopyName(name: string, taken: Record<string, unknown>) {
  let target = `${name} copy`;
  for (let i = 2; target in taken; i++) target = `${name} copy ${i}`;
  return target;
}
